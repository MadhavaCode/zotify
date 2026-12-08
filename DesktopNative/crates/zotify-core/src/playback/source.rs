//! Where the queue's songs come from, so more can be added as you listen.

use serde::{Deserialize, Serialize};

fn is_zero(n: &i32) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// kotlinx polymorphic JSON: `{"type":"list",…}` / `{"type":"library",…}`, defaults omitted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum QueueSource {
    /// A list that's in the queue in full: an album, playlist, artist or search results.
    /// [key] says which one (e.g. "playlist:<id>"), so its page can show when it's playing.
    #[serde(rename = "list")]
    WholeList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
    },
    /// The whole library ([genre] None) or one genre. Too big to queue at once (it can be tens
    /// of thousands of songs), so songs are added in batches as you listen: random songs
    /// while shuffle is on, otherwise the next page in order from [next_offset].
    /// [end_reached]: the last fetch found nothing new.
    /// [random]: random songs even with shuffle off. That's how music carries on after a list
    /// (an album, playlist, …) has run out, like autoplay.
    #[serde(rename = "library", rename_all = "camelCase")]
    Library {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        genre: Option<String>,
        #[serde(default, skip_serializing_if = "is_zero")]
        next_offset: i32,
        #[serde(default, skip_serializing_if = "is_false")]
        end_reached: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        random: bool,
    },
}

impl Default for QueueSource {
    fn default() -> Self {
        QueueSource::WholeList { key: None }
    }
}

impl QueueSource {
    pub fn whole_list(key: Option<String>) -> Self {
        QueueSource::WholeList { key }
    }

    pub fn library(genre: Option<String>) -> Self {
        QueueSource::Library { genre, next_offset: 0, end_reached: false, random: false }
    }

    pub fn is_library(&self) -> bool {
        matches!(self, QueueSource::Library { .. })
    }

    pub fn is_whole_list(&self) -> bool {
        matches!(self, QueueSource::WholeList { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_matches_kotlinx() {
        assert_eq!(serde_json::to_string(&QueueSource::default()).unwrap(), r#"{"type":"list"}"#);
        assert_eq!(serde_json::to_string(&QueueSource::whole_list(Some("album:1".into()))).unwrap(), r#"{"type":"list","key":"album:1"}"#);
        assert_eq!(serde_json::to_string(&QueueSource::library(None)).unwrap(), r#"{"type":"library"}"#);
        let full = QueueSource::Library { genre: Some("Rock".into()), next_offset: 100, end_reached: true, random: true };
        let text = serde_json::to_string(&full).unwrap();
        assert_eq!(text, r#"{"type":"library","genre":"Rock","nextOffset":100,"endReached":true,"random":true}"#);
        assert_eq!(serde_json::from_str::<QueueSource>(&text).unwrap(), full);
        assert_eq!(
            serde_json::from_str::<QueueSource>(r#"{"random":true,"type":"library","x":1}"#).unwrap(),
            QueueSource::Library { genre: None, next_offset: 0, end_reached: false, random: true }
        );
    }
}
