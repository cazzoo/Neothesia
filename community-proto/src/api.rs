//! Serde types of the `/v1` API.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiErrorCode {
    NicknameTaken,
    NicknameInvalid,
    BadSignature,
    ClockSkew,
    Replay,
    RateLimited,
    Banned,
    UploadBlocked,
    Struck,
    AlreadyShared,
    RightsRequired,
    InvalidFile,
    TooLarge,
    NotFound,
    NotOwner,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiError {
    pub code: ApiErrorCode,
    pub message: String,
    /// Set for `AlreadyShared`: the item that already exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing: Option<ItemSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Song,
    Course,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemSummary {
    pub kind: ItemKind,
    pub id: String,
    pub title: String,
    /// Artist for a song, description for a course.
    pub subtitle: String,
    pub difficulty: u8,
    pub tags: Vec<String>,
    pub uploader: String,
    pub downloads: u64,
    pub uploaded_at: i64,
    pub version: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    New,
    Popular,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub sort: Sort,
    #[serde(default)]
    pub page: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ListPage {
    pub items: Vec<ItemSummary>,
    pub page: u32,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateAccount {
    pub nickname: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub nickname: String,
    pub public_key: String,
}

/// The multipart `meta` part (JSON) of an upload; the file goes in the `file` part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShareMeta {
    pub title: String,
    pub subtitle: String,
    pub difficulty: u8,
    pub tags: Vec<String>,
    pub rights_confirmed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportReason {
    Copyright,
    Broken,
    Offensive,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub kind: ItemKind,
    pub id: String,
    pub reason: ReportReason,
    #[serde(default)]
    pub note: Option<String>,
}

/// Returned by `GET /v1/info`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ServerInfo {
    #[serde(default)]
    pub takedown_contact: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_are_snake_case() {
        let e = ApiError { code: ApiErrorCode::ClockSkew, message: "m".into(), existing: None };
        let json = serde_json::to_string(&e).unwrap();
        assert!(json.contains("\"clock_skew\""));
        assert!(!json.contains("existing"));
        assert_eq!(serde_json::from_str::<ApiError>(&json).unwrap(), e);
    }
}
