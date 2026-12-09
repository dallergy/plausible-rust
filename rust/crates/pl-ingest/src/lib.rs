//! Event ingestion: request parsing, enrichment, user id, sessions, hand-off to the writer.
//! Port of upstream `Plausible.Ingestion.*` and `Plausible.Session.CacheStore`.

pub mod channel;
pub mod city_overrides;
pub mod geo;
pub mod pipeline;
pub mod request;
pub mod sessions;
pub mod source;
pub mod ua;
pub mod user_id;

pub use pipeline::{Ingestor, Outcome, SiteMap};
pub use request::{parse_request, Request, RequestErrors};
