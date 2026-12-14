pub mod cinema;
pub mod controls;
pub mod help;
pub mod owner;
pub mod player;
pub mod search;

use std::sync::Arc;

use ferogram::update::{CallbackQuery, IncomingMessage, ParticipantUpdate};

use crate::helpers;
use crate::state::AppState;

pub async fn dispatch_message(state: &Arc<AppState>, msg: IncomingMessage) {
    if msg.outgoing() {
        return;
    }
    if helpers::handle_input_message(state, &msg).await {
        return;
    }
    if owner::handle_input_state_if_waiting(state, &msg).await {
        return;
    }
    if owner::handle_message(state, &msg).await {
        return;
    }
    if player::handle_message(state, &msg).await {
        return;
    }
    if help::handle_message(state, &msg).await {
        return;
    }
    if cinema::handle_message(state, &msg).await {
        return;
    }
    if search::handle_message(state, &msg).await {
        return;
    }
    let _ = controls::handle_message(state, &msg).await;
}

pub async fn dispatch_callback(state: &Arc<AppState>, query: CallbackQuery) {
    if !helpers::handle_callback(state, &query).await
        && !owner::handle_callback(state, &query).await
        && !help::handle_callback(state, &query).await
        && !cinema::handle_callback(state, &query).await
        && !search::handle_callback(state, &query).await
        && !controls::handle_callback(state, &query).await
    {
        let _ = player::handle_callback(state, &query).await;
    }

    if !state.is_callback_answered(query.query_id).await && !query.is_answered() {
        let _ = query.answer().send(&state.bot).await;
    }
}

pub async fn dispatch_participant(state: &Arc<AppState>, upd: ParticipantUpdate) {
    player::handle_participant_update(state, &upd).await;
}
