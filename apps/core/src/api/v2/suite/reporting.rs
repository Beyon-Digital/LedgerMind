//! Reports on the wire (spec `.kiro/specs/suite-docs-email-reports/`, sections 9
//! to 11): their commands. The reads are in `reads.rs`, where the Copilot read
//! registry is generated from.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use axum::Router;

use crate::api::v2::wire::{self, ParseEnum};
use crate::finance::reporting::cash_flow::{self, CashClass};
use crate::AppState;

impl ParseEnum for CashClass {
    fn parse_wire(s: &str) -> Option<Self> {
        CashClass::parse(s)
    }
}

/// `reporting.cash_flow.classify`.
async fn classify(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, cash_flow::OP_CLASSIFY, |c| {
        Box::pin(async move {
            let account = c.uuid("account_id")?;
            let class = c.parse_enum("cash_class")?;
            Ok(cash_flow::classify(c.registry, c.ctx, c.key(), account, class).await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/api/v2/finance/commands/reporting.cash_flow.classify",
        post(classify),
    )
}
