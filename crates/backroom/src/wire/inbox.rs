//! The header's inbox, notifications and the banner.

use serde::Serialize;

use crate::actors::ActorNames;
use crate::notify::{Marked, NoticeView, ReadAll};

/// `GET /inbox`: the header's counts in one read.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Inbox {
    /// Requests waiting for the caller's decision.
    pub approvals_waiting: u64,
    /// Unread notices, exact up to 99 (`100` means more); `null` for agents and services.
    pub notifications_unread: Option<u64>,
    /// The caller's queued and running runs.
    pub runs_active: u64,
    /// Whether the Approvals link shows.
    pub has_approvals: bool,
}

/// `GET /notifications`: a page of the caller's notices, newest first, with their senders' names.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct NoticePage {
    /// The notices.
    pub data: Vec<NoticeView>,
    /// Whether older notices follow.
    pub has_more: bool,
    /// The senders' names.
    pub actors: ActorNames,
}

/// `POST /notifications`: the new notice's ID.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct NoticeCreated {
    /// The notice.
    pub data: NoticeId,
}

/// A notice's ID.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct NoticeId {
    /// The ID.
    pub id: String,
}

/// `POST /notifications/{id}/read`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct MarkedReply {
    /// The notice.
    pub data: Marked,
}

/// `POST /notifications/read-all`.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct ReadAllReply {
    /// What it did.
    pub data: ReadAll,
}

/// `GET /banner`: the panel's banner, or `null` when there is none to show.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct BannerReply {
    /// The banner.
    pub banner: Option<Banner>,
}

/// A banner's wire form (`backroom::banner::Banner::wire`).
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct Banner {
    /// 1–64 of `[A-Za-z0-9._-]`.
    pub id: String,
    /// The tone.
    pub tone: crate::Tone,
    /// The message, trimmed.
    pub message: String,
    /// A link after the message, dropped when it isn't safe.
    pub link: Option<BannerLink>,
    /// Whether people may dismiss it.
    pub dismissible: bool,
}

/// A banner's link.
#[derive(Serialize)]
#[cfg_attr(feature = "wire-contract", derive(schemars::JsonSchema))]
pub struct BannerLink {
    /// 1–40 characters.
    pub label: String,
    /// A path on this host or an `http(s)` URL.
    pub href: String,
}
