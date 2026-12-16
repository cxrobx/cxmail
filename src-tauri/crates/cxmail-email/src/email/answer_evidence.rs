//! Build the bounded, numbered evidence for an explicit Ask Mail request.
use crate::{db, error::AppError};
use db::knowledge::{KnowledgeHit, CHUNK_CHARS};
use db::search::{SearchFilters, SearchResult, HIGHLIGHT_END, HIGHLIGHT_START};
use rusqlite::Connection;
use std::collections::HashMap;

fn key(result: &SearchResult) -> (String, String, u32) {
    (
        result.account_id.clone(),
        result.folder_name.clone(),
        result.uid,
    )
}

/// Whole-message search can match a sentence far past the beginning of a
/// letter. Anchor a contiguous excerpt on a matching token. The FTS preview
/// can contain ellipses and markup, so never substitute it for a body quote.
fn excerpt(body: &str, snippet: &str) -> String {
    let matched = snippet
        .split_once(HIGHLIGHT_START)
        .and_then(|(_, suffix)| suffix.split_once(HIGHLIGHT_END))
        .map(|(term, _)| term)
        .filter(|term| !term.is_empty());
    let start = matched
        .and_then(|term| body.find(term))
        .map(|offset| {
            body[..offset]
                .chars()
                .count()
                .saturating_sub(CHUNK_CHARS / 3)
        })
        .unwrap_or(0);
    body.chars().skip(start).take(CHUNK_CHARS).collect()
}

pub fn retrieve(
    c: &Connection,
    filters: &SearchFilters,
    mut meaning: Vec<KnowledgeHit>,
) -> Result<Vec<KnowledgeHit>, AppError> {
    const LIMIT: usize = 8;
    let strict = super::search_parse::requires_literal_match(filters.keywords.as_deref());
    let docs = if strict {
        // Exclusions apply to an entire message, not only a matching chunk.
        meaning.clear();
        Vec::new()
    } else {
        db::knowledge::ranked_documents(c, filters, 50)?
    };
    let classic = db::search::ranked_search(c, filters, 50, false)?;
    let lanes = vec![
        (0.6, docs.iter().map(|h| h.result.clone()).collect()),
        (1.0, classic),
        (1.0, meaning.iter().map(|h| h.result.clone()).collect()),
    ];
    // Descriptions and bodies often match *both* lexical lanes. Preserve a
    // place for the best independent above-threshold paraphrase even when
    // eight keyword hits earn both scores. Fuse collapses mailbox copies first.
    let mut ranked = super::hybrid_search::fuse(c, lanes)?;
    if let Some(i) = ranked
        .iter()
        .position(|r| r.semantic_match)
        .filter(|i| *i >= LIMIT)
    {
        ranked.swap(i, LIMIT - 1);
    }
    let mut passages: HashMap<_, _> = meaning
        .into_iter()
        .chain(docs)
        .map(|h| (key(&h.result), h))
        .collect();
    let mut sources = Vec::new();
    for result in ranked.into_iter().take(LIMIT) {
        if let Some(hit) = passages.remove(&key(&result)) {
            sources.push(hit);
            continue;
        }
        let body = db::messages::get_body(c, &result.account_id, &result.folder_name, result.uid)?
            .and_then(|b| b.plain_text)
            .filter(|s| !s.trim().is_empty());
        let (source, text) = match body {
            Some(body) => ("Email", excerpt(&body, &result.snippet)),
            None => (
                "Preview",
                result
                    .snippet
                    .replace([HIGHLIGHT_START, HIGHLIGHT_END], "")
                    .chars()
                    .take(CHUNK_CHARS)
                    .collect(),
            ),
        };
        sources.push(KnowledgeHit {
            result,
            source: source.into(),
            text,
            semantic: false,
        });
    }
    Ok(sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_phrase_uses_the_actual_passage_even_in_long_multibyte_mail() {
        let body = format!(
            "{}unique amount $910.00{}",
            "🍎".repeat(2200),
            "後".repeat(2200)
        );
        let text = excerpt(
            &body,
            &format!("{HIGHLIGHT_START}unique amount{HIGHLIGHT_END}"),
        );
        assert!(body.contains(&text));
        assert!(text.contains("unique amount $910.00"));
        assert_eq!(text.chars().count(), CHUNK_CHARS);
    }
}
