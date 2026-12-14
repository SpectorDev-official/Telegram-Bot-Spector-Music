use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use reqwest::header::{AUTHORIZATION, RANGE, USER_AGENT};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, RwLock, watch};
use tracing::{debug, warn};

const CHUNK_SIZE: u64 = 2 * 1024 * 1024;
const MAX_CACHED_CHUNKS: usize = 24;
const MAX_TARGETS: usize = 64;
const CHUNK_FETCH_TIMEOUT: Duration = Duration::from_secs(30);
const PROXY_USER_AGENT: &str = "SpectorMediaPlayer/2.0";

type ChunkWatchVal = Option<Result<Arc<Vec<u8>>, String>>;

#[derive(Clone)]
struct StreamMeta {
    total_size: Option<u64>,
    content_type: String,
}

struct ChunkSlot {
    tx: watch::Sender<ChunkWatchVal>,
    _keep_rx: watch::Receiver<ChunkWatchVal>,
    seq: u64,
}

struct StreamTarget {
    key: String,
    upstream_url: String,
    relay_token_fn: Arc<dyn Fn() -> futures::future::BoxFuture<'static, Option<String>> + Send + Sync>,
    refresh_token_fn: Arc<dyn Fn() -> futures::future::BoxFuture<'static, Option<String>> + Send + Sync>,
    use_relay_auth: bool,
    meta: RwLock<Option<StreamMeta>>,
    chunks: Mutex<HashMap<u64, Arc<ChunkSlot>>>,
    last_used: RwLock<Instant>,
}

struct ProxyInner {
    http: reqwest::Client,
    targets: RwLock<HashMap<String, Arc<StreamTarget>>>,
    url_to_key: RwLock<HashMap<String, String>>,
    chunk_lru: Mutex<VecDeque<(String, u64, u64)>>,
    seq: AtomicU64,
}

pub struct StreamProxy {
    addr: SocketAddr,
    inner: Arc<ProxyInner>,
}

impl StreamProxy {
    pub async fn start(http: reqwest::Client) -> anyhow::Result<Arc<Self>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let inner = Arc::new(ProxyInner {
            http,
            targets: RwLock::new(HashMap::new()),
            url_to_key: RwLock::new(HashMap::new()),
            chunk_lru: Mutex::new(VecDeque::new()),
            seq: AtomicU64::new(1),
        });
        let accept_inner = Arc::clone(&inner);
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((socket, _peer)) => {
                        let srv = Arc::clone(&accept_inner);
                        tokio::spawn(async move {
                            handle_connection(srv, socket).await;
                        });
                    }
                    Err(e) => {
                        warn!("Cinema stream proxy accept error: {e}");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        });
        Ok(Arc::new(Self { addr, inner }))
    }

    pub async fn register_target<F1, F2>(
        &self,
        upstream_url: String,
        use_relay_auth: bool,
        filename_hint: &str,
        get_token: F1,
        refresh_token: F2,
    ) -> String
    where
        F1: Fn() -> futures::future::BoxFuture<'static, Option<String>> + Send + Sync + 'static,
        F2: Fn() -> futures::future::BoxFuture<'static, Option<String>> + Send + Sync + 'static,
    {
        if let Some(existing_key) = self.inner.url_to_key.read().await.get(&upstream_url).cloned()
            && let Some(t) = self.inner.targets.read().await.get(&existing_key).cloned()
        {
            *t.last_used.write().await = Instant::now();
            return self.local_url(&existing_key, filename_hint);
        }

        let key = uuid::Uuid::new_v4().simple().to_string()[..16].to_string();
        let target = Arc::new(StreamTarget {
            key: key.clone(),
            upstream_url: upstream_url.clone(),
            relay_token_fn: Arc::new(get_token),
            refresh_token_fn: Arc::new(refresh_token),
            use_relay_auth,
            meta: RwLock::new(None),
            chunks: Mutex::new(HashMap::new()),
            last_used: RwLock::new(Instant::now()),
        });

        let mut targets = self.inner.targets.write().await;
        if targets.len() >= MAX_TARGETS {
            let mut oldest_key: Option<(String, Instant)> = None;
            for (k, v) in targets.iter() {
                let ts = *v.last_used.read().await;
                if oldest_key.as_ref().is_none_or(|(_, ots)| ts < *ots) {
                    oldest_key = Some((k.clone(), ts));
                }
            }
            if let Some((ok, _)) = oldest_key
                && let Some(removed) = targets.remove(&ok)
            {
                self.inner.url_to_key.write().await.remove(&removed.upstream_url);
            }
        }
        targets.insert(key.clone(), target);
        drop(targets);
        self.inner.url_to_key.write().await.insert(upstream_url, key.clone());
        self.local_url(&key, filename_hint)
    }

    fn local_url(&self, key: &str, hint: &str) -> String {
        let ext = if hint.to_ascii_lowercase().contains(".mp4") {
            "media.mp4"
        } else {
            "media.mkv"
        };
        format!("http://{}/s/{}/{}", self.addr, key, ext)
    }
}

async fn handle_connection(inner: Arc<ProxyInner>, socket: TcpStream) {
    let _ = socket.set_nodelay(true);
    let (read_half, mut write_half) = socket.into_split();
    let mut reader = BufReader::new(read_half);

    let mut request_line = String::new();
    match reader.read_line(&mut request_line).await {
        Ok(0) | Err(_) => return,
        Ok(_) => {}
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_ascii_uppercase();
    let path_raw = parts.next().unwrap_or("/");
    if method != "GET" && method != "HEAD" {
        let _ = write_simple_error(&mut write_half, 405, "Method Not Allowed").await;
        return;
    }

    let mut range_header: Option<String> = None;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':')
                    && k.trim().eq_ignore_ascii_case("range")
                {
                    range_header = Some(v.trim().to_string());
                }
            }
        }
    }

    let clean_path = path_raw.split('?').next().unwrap_or(path_raw);
    let mut segs = clean_path.trim_start_matches('/').split('/');
    let Some("s") = segs.next() else {
        let _ = write_simple_error(&mut write_half, 404, "Not Found").await;
        return;
    };
    let Some(key) = segs.next() else {
        let _ = write_simple_error(&mut write_half, 404, "Not Found").await;
        return;
    };

    let target = { inner.targets.read().await.get(key).cloned() };
    let Some(target) = target else {
        let _ = write_simple_error(&mut write_half, 404, "Stream Not Found").await;
        return;
    };
    *target.last_used.write().await = Instant::now();

    let range_spec = match parse_http_range(range_header.as_deref()) {
        Ok(r) => r,
        Err(_) => {
            let _ = write_simple_error(&mut write_half, 416, "Range Not Satisfiable").await;
            return;
        }
    };

    // Ensure chunk 0 (or metadata) is loaded if we have a suffix range or need total size for headers.
    let (start_offset, end_opt, is_range_req) = match range_spec {
        HttpRangeSpec::None => (0_u64, None, false),
        HttpRangeSpec::FromTo(s, e) => (s, e, true),
        HttpRangeSpec::Suffix(suffix_len) => {
            if get_or_fetch_chunk(&inner, &target, 0).await.is_err() {
                let _ = write_simple_error(&mut write_half, 502, "Bad Gateway").await;
                return;
            }
            let total_opt = target.meta.read().await.as_ref().and_then(|m| m.total_size);
            let Some(total) = total_opt.filter(|&t| t > 0) else {
                let _ = write_simple_error(&mut write_half, 416, "Range Not Satisfiable").await;
                return;
            };
            let s = total.saturating_sub(suffix_len);
            (s, Some(total - 1), true)
        }
    };

    let first_chunk_idx = start_offset / CHUNK_SIZE;
    let first_chunk = match get_or_fetch_chunk(&inner, &target, first_chunk_idx).await {
        Ok(c) => c,
        Err(e) => {
            warn!("StreamProxy initial chunk {} failed: {e}", first_chunk_idx);
            let _ = write_simple_error(&mut write_half, 502, "Bad Gateway").await;
            return;
        }
    };

    let meta = target
        .meta
        .read()
        .await
        .clone()
        .unwrap_or_else(|| StreamMeta {
            total_size: None,
            content_type: String::from("application/octet-stream"),
        });

    let total_size = meta.total_size;
    if let Some(total) = total_size
        && (total == 0 || start_offset >= total)
    {
        let _ = write_half
            .write_all(
                format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .await;
        return;
    }

    if method == "HEAD" {
        let len_hdr = total_size
            .map(|t| format!("Content-Length: {t}\r\n"))
            .unwrap_or_default();
        let hdr = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\n{len_hdr}Connection: close\r\n\r\n",
            meta.content_type
        );
        let _ = write_half.write_all(hdr.as_bytes()).await;
        let _ = write_half.shutdown().await;
        return;
    }

    let final_end_opt = match (end_opt, total_size) {
        (Some(e), Some(total)) => Some(e.min(total - 1)),
        (Some(e), None) => Some(e),
        (None, Some(total)) => Some(total - 1),
        (None, None) => None,
    };

    if let Some(end) = final_end_opt
        && end < start_offset
    {
        let _ = write_simple_error(&mut write_half, 416, "Range Not Satisfiable").await;
        return;
    }

    let hdr = if is_range_req {
        match (final_end_opt, total_size) {
            (Some(end), Some(total)) => format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                meta.content_type,
                start_offset,
                end,
                total,
                end - start_offset + 1
            ),
            (Some(end), None) => format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {}-{}/*\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                meta.content_type,
                start_offset,
                end,
                end - start_offset + 1
            ),
            _ => format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                meta.content_type
            ),
        }
    } else {
        let len_hdr = total_size
            .map(|t| format!("Content-Length: {t}\r\n"))
            .unwrap_or_default();
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\n{len_hdr}Connection: close\r\n\r\n",
            meta.content_type
        )
    };

    if write_half.write_all(hdr.as_bytes()).await.is_err() {
        return;
    }

    let mut pos = start_offset;
    let mut cur_chunk_idx = first_chunk_idx;
    let mut cur_bytes = first_chunk;

    loop {
        if cur_bytes.is_empty() {
            break;
        }
        let chunk_base = cur_chunk_idx * CHUNK_SIZE;
        let in_chunk_off = (pos.saturating_sub(chunk_base)) as usize;
        if in_chunk_off >= cur_bytes.len() {
            break;
        }

        let avail = cur_bytes.len() - in_chunk_off;
        let to_send = match final_end_opt {
            Some(end) => avail.min((end - pos + 1) as usize),
            None => avail,
        };
        if to_send == 0 {
            break;
        }

        // Prefetch next chunk in background during multi-chunk sequential reads
        let want_more_after_this = final_end_opt
            .map(|end| pos + (to_send as u64) <= end)
            .unwrap_or(true);
        if want_more_after_this {
            spawn_prefetch(Arc::clone(&inner), Arc::clone(&target), cur_chunk_idx + 1);
        }

        if write_half
            .write_all(&cur_bytes[in_chunk_off..in_chunk_off + to_send])
            .await
            .is_err()
        {
            return;
        }

        pos += to_send as u64;
        if !want_more_after_this {
            break;
        }

        cur_chunk_idx += 1;
        cur_bytes = match get_or_fetch_chunk(&inner, &target, cur_chunk_idx).await {
            Ok(next) => next,
            Err(e) => {
                warn!("StreamProxy mid-stream chunk {} failed: {e}", cur_chunk_idx);
                break;
            }
        };
    }
    let _ = write_half.shutdown().await;
}

fn spawn_prefetch(inner: Arc<ProxyInner>, target: Arc<StreamTarget>, chunk_idx: u64) {
    tokio::spawn(async move {
        if let Some(total) = target.meta.read().await.as_ref().and_then(|m| m.total_size)
            && chunk_idx * CHUNK_SIZE >= total
        {
            return;
        }
        let already = target.chunks.lock().await.contains_key(&chunk_idx);
        if !already {
            let _ = get_or_fetch_chunk(&inner, &target, chunk_idx).await;
        }
    });
}

async fn get_or_fetch_chunk(
    inner: &Arc<ProxyInner>,
    target: &Arc<StreamTarget>,
    chunk_idx: u64,
) -> Result<Arc<Vec<u8>>, String> {
    let meta_total = {
        let g = target.meta.read().await;
        g.as_ref().and_then(|m| m.total_size)
    };
    if let Some(total) = meta_total
        && chunk_idx * CHUNK_SIZE >= total
    {
        return Ok(Arc::new(Vec::new()));
    }

    enum Action {
        Wait(watch::Receiver<ChunkWatchVal>),
        Fetch(Arc<ChunkSlot>),
        Ready(Arc<Vec<u8>>),
    }

    let action = {
        let mut chunks = target.chunks.lock().await;
        let existing_state = chunks.get(&chunk_idx).map(|existing| {
            (existing.tx.borrow().clone(), existing.tx.subscribe())
        });
        match existing_state {
            Some((Some(Ok(bytes)), _)) => Action::Ready(bytes),
            Some((None, rx)) => Action::Wait(rx),
            Some((Some(Err(_)), _)) | None => {
                let (tx, _keep_rx) = watch::channel(None);
                let seq = inner.seq.fetch_add(1, Ordering::Relaxed);
                let slot = Arc::new(ChunkSlot { tx, _keep_rx, seq });
                chunks.insert(chunk_idx, Arc::clone(&slot));
                Action::Fetch(slot)
            }
        }
    };

    let slot = match action {
        Action::Ready(bytes) => return Ok(bytes),
        Action::Wait(rx) => return wait_for_slot(rx).await,
        Action::Fetch(slot) => slot,
    };

    let res = fetch_chunk_with_retry(inner, target, chunk_idx).await;
    match &res {
        Ok(bytes) => {
            slot.tx.send_replace(Some(Ok(Arc::clone(bytes))));
            record_chunk_lru(inner, &target.key, chunk_idx, slot.seq).await;
        }
        Err(e) => {
            slot.tx.send_replace(Some(Err(e.clone())));
            target.chunks.lock().await.remove(&chunk_idx);
        }
    }
    res
}

async fn wait_for_slot(mut rx: watch::Receiver<ChunkWatchVal>) -> Result<Arc<Vec<u8>>, String> {
    loop {
        if let Some(ref val) = *rx.borrow() {
            return val.clone();
        }
        if rx.changed().await.is_err() {
            return Err(String::from("chunk waiter closed"));
        }
    }
}

async fn record_chunk_lru(inner: &Arc<ProxyInner>, target_key: &str, chunk_idx: u64, seq: u64) {
    let mut evicted = Vec::new();
    {
        let mut q = inner.chunk_lru.lock().await;
        q.push_back((target_key.to_string(), chunk_idx, seq));
        while q.len() > MAX_CACHED_CHUNKS {
            if let Some(old) = q.pop_front() {
                evicted.push(old);
            }
        }
    }
    if evicted.is_empty() {
        return;
    }
    let targets = inner.targets.read().await;
    for (tk, cidx, old_seq) in evicted {
        if let Some(t) = targets.get(&tk) {
            let mut map = t.chunks.lock().await;
            if let Some(slot) = map.get(&cidx)
                && slot.seq == old_seq
            {
                map.remove(&cidx);
            }
        }
    }
}

async fn fetch_chunk_with_retry(
    inner: &ProxyInner,
    target: &StreamTarget,
    chunk_idx: u64,
) -> Result<Arc<Vec<u8>>, String> {
    let start = chunk_idx * CHUNK_SIZE;
    let end = if let Some(total) = target.meta.read().await.as_ref().and_then(|m| m.total_size) {
        if start >= total {
            return Ok(Arc::new(Vec::new()));
        }
        (start + CHUNK_SIZE - 1).min(total - 1)
    } else {
        start + CHUNK_SIZE - 1
    };

    let range_val = format!("bytes={start}-{end}");
    let mut last_err = String::from("upstream failed");

    for attempt in 0..3 {
        let mut req = inner
            .http
            .get(&target.upstream_url)
            .timeout(CHUNK_FETCH_TIMEOUT)
            .header(USER_AGENT, PROXY_USER_AGENT)
            .header(RANGE, &range_val);

        if target.use_relay_auth {
            let tok_opt = if attempt > 0 && last_err.contains("HTTP 401") {
                (target.refresh_token_fn)().await
            } else {
                (target.relay_token_fn)().await
            };
            if let Some(tok) = tok_opt {
                req = req.header(AUTHORIZATION, format!("Bearer {tok}"));
            }
        }

        match req.send().await {
            Ok(resp) => {
                let code = resp.status().as_u16();
                if code == 416 {
                    if let Some(cr) = resp.headers().get("content-range").and_then(|v| v.to_str().ok())
                        && let Some(total) = parse_content_range_total(cr)
                    {
                        let ct = target
                            .meta
                            .read()
                            .await
                            .as_ref()
                            .map(|m| m.content_type.clone())
                            .unwrap_or_else(|| String::from("application/octet-stream"));
                        *target.meta.write().await = Some(StreamMeta {
                            total_size: Some(total),
                            content_type: ct,
                        });
                    }
                    return Ok(Arc::new(Vec::new()));
                }
                if code == 206 || code == 200 {
                    let ct = resp
                        .headers()
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .map(str::trim)
                        .filter(|s| !s.is_empty() && !s.contains("text/html") && !s.contains("application/json"))
                        .unwrap_or("application/octet-stream")
                        .to_string();
                    let parsed_total = resp
                        .headers()
                        .get("content-range")
                        .and_then(|v| v.to_str().ok())
                        .and_then(parse_content_range_total)
                        .or_else(|| {
                            (code == 200 && start == 0)
                                .then(|| {
                                    resp.headers()
                                        .get("content-length")
                                        .and_then(|v| v.to_str().ok())
                                        .and_then(|s| s.parse::<u64>().ok())
                                })
                                .flatten()
                        });
                    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
                    if target.meta.read().await.is_none() || parsed_total.is_some() {
                        let prev_total = target.meta.read().await.as_ref().and_then(|m| m.total_size);
                        *target.meta.write().await = Some(StreamMeta {
                            total_size: parsed_total.or(prev_total),
                            content_type: ct,
                        });
                    }
                    debug!(
                        target = %target.key,
                        chunk = chunk_idx,
                        bytes = bytes.len(),
                        "Fetched stream chunk"
                    );
                    return Ok(Arc::new(bytes.to_vec()));
                }
                last_err = format!("HTTP {code}");
                if code == 403 || code == 404 {
                    break;
                }
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }
        tokio::time::sleep(Duration::from_millis(350 * (attempt as u64 + 1))).await;
    }

    Err(last_err)
}

enum HttpRangeSpec {
    None,
    FromTo(u64, Option<u64>),
    Suffix(u64),
}

fn parse_http_range(raw: Option<&str>) -> Result<HttpRangeSpec, ()> {
    let Some(hdr) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(HttpRangeSpec::None);
    };
    let Some(spec) = hdr.strip_prefix("bytes=").or_else(|| hdr.strip_prefix("BYTES=")) else {
        return Err(());
    };
    let first = spec.split(',').next().unwrap_or("").trim();
    let Some((a, b)) = first.split_once('-') else {
        return Err(());
    };
    let a = a.trim();
    let b = b.trim();
    if a.is_empty() {
        let suf: u64 = b.parse().map_err(|_| ())?;
        if suf == 0 {
            return Err(());
        }
        return Ok(HttpRangeSpec::Suffix(suf));
    }
    let start: u64 = a.parse().map_err(|_| ())?;
    let end = if b.is_empty() {
        None
    } else {
        let e: u64 = b.parse().map_err(|_| ())?;
        if e < start {
            return Err(());
        }
        Some(e)
    };
    Ok(HttpRangeSpec::FromTo(start, end))
}

fn parse_content_range_total(cr: &str) -> Option<u64> {
    let (_, total_part) = cr.rsplit_once('/')?;
    total_part.trim().parse::<u64>().ok()
}

async fn write_simple_error(w: &mut tokio::net::tcp::OwnedWriteHalf, code: u16, msg: &str) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {code} {msg}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    w.write_all(resp.as_bytes()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn proxy_serves_ranged_and_full_bytes_from_mock_upstream() {
        use tokio::io::AsyncReadExt;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = listener.local_addr().unwrap();
        let payload: Vec<u8> = (0..(CHUNK_SIZE as usize * 2 + 123))
            .map(|i| (i % 251) as u8)
            .collect();
        let payload_arc = Arc::new(payload.clone());
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let p = Arc::clone(&payload_arc);
                tokio::spawn(async move {
                    let mut r = BufReader::new(&mut s);
                    let mut line = String::new();
                    let _ = r.read_line(&mut line).await;
                    let mut start = 0usize;
                    let mut end = p.len() - 1;
                    loop {
                        let mut h = String::new();
                        let Ok(n) = r.read_line(&mut h).await else {
                            return;
                        };
                        if n == 0 || h.trim().is_empty() {
                            break;
                        }
                        if let Some((_, val)) = h.split_once(':')
                            && h.to_ascii_lowercase().starts_with("range:")
                            && let Some(b) = val.trim().strip_prefix("bytes=")
                            && let Some((sa, sb)) = b.split_once('-')
                        {
                            start = sa.trim().parse().unwrap_or(0);
                            end = sb.trim().parse().unwrap_or(p.len() - 1).min(p.len() - 1);
                        }
                    }
                    let slice = &p[start..=end];
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: video/x-matroska\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                        p.len(),
                        slice.len()
                    );
                    let _ = s.write_all(hdr.as_bytes()).await;
                    let _ = s.write_all(slice).await;
                });
            }
        });

        let http = reqwest::Client::new();
        let proxy = StreamProxy::start(http.clone()).await.unwrap();
        let local_url = proxy
            .register_target(
                format!("http://{mock_addr}/movie.mkv"),
                true,
                "movie.mkv",
                || Box::pin(async { Some(String::from("mcr_test")) }),
                || Box::pin(async { Some(String::from("mcr_test")) }),
            )
            .await;

        let resp = tokio::time::timeout(
            Duration::from_secs(5),
            http.get(&local_url).header(RANGE, "bytes=100-3000000").send(),
        )
        .await
        .expect("GET send timeout")
        .unwrap();
        assert_eq!(resp.status().as_u16(), 206);
        let got = tokio::time::timeout(Duration::from_secs(5), resp.bytes())
            .await
            .expect("GET body timeout")
            .unwrap();
        assert_eq!(&got[..], &payload[100..=3000000]);

        let mut tcp = TcpStream::connect(proxy.addr).await.unwrap();
        let key_path = local_url.split(&proxy.addr.to_string()).nth(1).unwrap();
        tcp.write_all(format!("HEAD {key_path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut head_raw = String::new();
        tokio::time::timeout(Duration::from_secs(5), tcp.read_to_string(&mut head_raw))
            .await
            .expect("HEAD read timeout")
            .unwrap();
        assert!(head_raw.contains("200 OK"));
        assert!(head_raw.contains(&format!("Content-Length: {}", payload.len())));
    }
}
