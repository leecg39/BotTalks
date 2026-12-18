use crate::error::{CoreError, CoreResult};
use crate::models::{SelfChatAttachment, SelfChatDraft, SelfChatNote, SelfChatState, now_ms};
use regex::Regex;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::OnceLock;

const MAX_TEXT: usize = 12_000;
const MAX_ATTACHMENTS: usize = 10;

fn note_id_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$").unwrap())
}

fn is_valid_format(format: &str) -> bool {
    matches!(format, "blog" | "threads" | "instagram")
}

fn validate_text(raw: Option<&str>, allow_empty: bool) -> CoreResult<String> {
    let text = raw.unwrap_or("").trim();
    let len = text.chars().count();
    if (!allow_empty && len == 0) || len > MAX_TEXT {
        return Err(CoreError::bad("내용을 1~12,000자로 적어 주세요"));
    }
    Ok(text.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddNoteInput {
    pub id: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub at: Option<i64>,
    #[serde(default)]
    pub attachments: Option<Vec<SelfChatAttachment>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveDraftInput {
    pub id: String,
    pub format: String,
    pub revision: u64,
    pub text: String,
}

pub fn add_note<F>(
    state: &mut SelfChatState,
    input: AddNoteInput,
    valid_media: F,
) -> CoreResult<bool>
where
    F: Fn(&str) -> bool,
{
    if !note_id_re().is_match(&input.id) {
        return Err(CoreError::bad("잘못된 메모 ID입니다"));
    }
    let attachments = match input.attachments {
        None => Vec::new(),
        Some(items) => {
            if items.len() > MAX_ATTACHMENTS {
                return Err(CoreError::bad("첨부는 10개까지입니다"));
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                if item.name.trim().is_empty() || !valid_media(&item.media) {
                    return Err(CoreError::bad("사진 또는 영상 첨부를 확인해 주세요"));
                }
                let name: String = item.name.chars().take(255).collect();
                out.push(SelfChatAttachment {
                    name,
                    media: item.media,
                });
            }
            out
        }
    };
    let text = validate_text(input.text.as_deref(), !attachments.is_empty())?;
    if let Some(existing) = state.notes.iter().find(|n| n.id == input.id) {
        if existing.text != text || existing.attachments != attachments {
            return Err(CoreError::conflict("이미 저장된 메모 ID입니다"));
        }
        return Ok(false);
    }
    let now = now_ms();
    let at = match input.at {
        Some(v) if v > 0 => v.min(now),
        _ => now,
    };
    state.notes.push(SelfChatNote {
        id: input.id,
        text,
        at,
        drafts: BTreeMap::new(),
        attachments,
    });
    state.notes.sort_by_key(|n| n.at);
    state.version += 1;
    Ok(true)
}

pub fn save_draft(state: &mut SelfChatState, input: SaveDraftInput) -> CoreResult<bool> {
    if !note_id_re().is_match(&input.id) {
        return Err(CoreError::bad("잘못된 메모 ID입니다"));
    }
    let note = state
        .notes
        .iter_mut()
        .find(|n| n.id == input.id)
        .ok_or_else(|| CoreError::not_found("메모를 찾을 수 없습니다"))?;
    if !is_valid_format(&input.format) {
        return Err(CoreError::bad("지원하지 않는 콘텐츠 형식입니다"));
    }
    let text = validate_text(Some(&input.text), false)?;
    if let Some(prev) = note.drafts.get(&input.format)
        && prev.text == text
    {
        return Ok(false);
    }
    let current_rev = note
        .drafts
        .get(&input.format)
        .map(|d| d.revision)
        .unwrap_or(0);
    if input.revision != current_rev {
        return Err(CoreError::conflict(
            "다른 기기에서 초안이 바뀌었습니다. 입력 내용을 복사한 뒤 다시 열어 주세요.",
        ));
    }
    note.drafts.insert(
        input.format,
        SelfChatDraft {
            text,
            revision: current_rev + 1,
        },
    );
    state.version += 1;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_idempotency_and_draft_revisions() {
        let mut st = SelfChatState::default();
        let id = "11111111-2222-3333-4444-555555555555".to_string();
        assert!(
            add_note(
                &mut st,
                AddNoteInput {
                    id: id.clone(),
                    text: Some("첫 메모".into()),
                    at: None,
                    attachments: None,
                },
                |_| false
            )
            .unwrap()
        );
        assert_eq!(st.version, 1);

        // Idempotent duplicate
        assert!(
            !add_note(
                &mut st,
                AddNoteInput {
                    id: id.clone(),
                    text: Some("첫 메모".into()),
                    at: None,
                    attachments: None,
                },
                |_| false
            )
            .unwrap()
        );
        assert_eq!(st.version, 1);

        // Conflicting duplicate -> 409
        let err = add_note(
            &mut st,
            AddNoteInput {
                id: id.clone(),
                text: Some("다른 내용".into()),
                at: None,
                attachments: None,
            },
            |_| false,
        )
        .unwrap_err();
        assert_eq!(err.status, 409);

        // Draft revision optimistic locking
        assert!(
            save_draft(
                &mut st,
                SaveDraftInput {
                    id: id.clone(),
                    format: "blog".into(),
                    revision: 0,
                    text: "블로그 초안".into(),
                }
            )
            .unwrap()
        );
        assert_eq!(st.version, 2);
        let conflict = save_draft(
            &mut st,
            SaveDraftInput {
                id,
                format: "blog".into(),
                revision: 0,
                text: "충돌 초안".into(),
            },
        )
        .unwrap_err();
        assert_eq!(conflict.status, 409);
    }
}
