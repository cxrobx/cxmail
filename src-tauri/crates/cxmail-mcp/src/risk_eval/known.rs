//! `cxmail-mcp --risk-eval --known`: the risk check on mail from people the
//! user corresponds with, scored the way a real read scores it.
//!
//! The base `--risk-eval` skips correspondents and scores everyone as
//! `Direction::External`, so its false-positive rate says nothing about
//! clients and vendors. That is where a false HIGH costs the most (an agent
//! working a client thread gets every call gated), and where the attack that
//! matters most lives: a vendor's hijacked mailbox, which passes SPF, DKIM
//! and DMARC and replies inside a real thread.
//!
//! Two sets:
//! * `known`: cached INBOX mail from established senders (not the user's own
//!   addresses), at most `--per-sender` each, scored with
//!   `Direction::Known` and the same local signals as `risk_prepare` in the
//!   MCP server. Real mail, assumed legitimate; `--referee` labels it.
//! * `hijack`: the synthetic lures in `hijack.json` (bank-detail changes,
//!   invoice links, credential asks, gift cards, wire urgency), each sent
//!   under a real established address, with passing authentication headers
//!   for that domain. No real message text is used for this set.
//!
//! Sending the `known` set means sending redacted client and colleague mail
//! to the model provider in bulk. Chris approved that for this eval on
//! 2026-12-16. Everything else follows the base harness: read-only database,
//! the triage gate's redacted payload, ids and scores only in the output, no
//! subject, body or address printed or written.

use super::{addresses, auc};
use cxmail_email::db;
use cxmail_email::email::{risk, risk_links, risk_model, triage_gate};
use futures::StreamExt;
use rusqlite::{Connection, OpenFlags};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

const MAX_MODEL_CALLS: usize = 2000;
const HIJACK: &str = include_str!("hijack.json");
/// Lures written after the ask pattern in `risk_links` was tuned on
/// `hijack.json`, and never used to tune it: the honest recall number.
const HOLDOUT: &str = include_str!("hijack-holdout.json");
/// Written after `MODEL_ESCALATION` was chosen from `HOLDOUT`: 10 lures and 6
/// `benign` controls (a known sender's new, innocent link), never tuned on.
const HOLDOUT2: &str = include_str!("hijack-holdout2.json");

struct Args {
    known: usize,
    per_sender: usize,
    hijack_senders: usize,
    out: PathBuf,
    concurrency: usize,
    referee: bool,
    model: bool,
    /// `--ids acct:uid,...`: score exactly these INBOX messages as the known
    /// set (sender standing still checked), e.g. to re-score a stored HIGH.
    ids: Option<Vec<String>>,
    /// base: the check without `email::risk_links` | rule: with it, as the
    /// MCP server runs it for known senders.
    variant: String,
    /// openai (the live Decisions model) | gemini (`risk_model::gemini`).
    provider: String,
    /// Real mail may go to Gemini only through a key on a billed Cloud
    /// project: the unpaid tier uses content to improve Google products.
    gemini_paid_tier: bool,
    /// Placeholder sender and recipient addresses in the model payload, for
    /// any provider (forced for Gemini without `--gemini-paid-tier`). Use it
    /// on both sides of a provider comparison: it moves scores.
    pseudonymize: bool,
}

fn parse_args() -> anyhow::Result<Args> {
    let mut a = Args {
        known: 400,
        per_sender: 5,
        hijack_senders: 36,
        out: PathBuf::from("risk-eval-known.jsonl"),
        concurrency: 4,
        referee: false,
        model: true,
        ids: None,
        variant: "rule".into(),
        provider: "openai".into(),
        gemini_paid_tier: false,
        pseudonymize: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--risk-eval" | "--known" => {}
            "--known-count" => a.known = it.next().unwrap_or_default().parse()?,
            "--per-sender" => a.per_sender = it.next().unwrap_or_default().parse::<usize>()?.max(1),
            "--hijack-senders" => a.hijack_senders = it.next().unwrap_or_default().parse()?,
            "--out" => a.out = PathBuf::from(it.next().unwrap_or_default()),
            "--concurrency" => a.concurrency = it.next().unwrap_or_default().parse::<usize>()?.clamp(1, 8),
            "--referee" => a.referee = true,
            "--no-model" => a.model = false,
            "--provider" => {
                a.provider = it.next().unwrap_or_default();
                anyhow::ensure!(["openai", "gemini"].contains(&a.provider.as_str()), "--provider openai|gemini");
            }
            "--gemini-paid-tier" => a.gemini_paid_tier = true,
            "--pseudonymize" => a.pseudonymize = true,
            "--variant" => {
                a.variant = it.next().unwrap_or_default();
                anyhow::ensure!(["base", "rule"].contains(&a.variant.as_str()), "--variant base|rule");
            }
            "--ids" => a.ids = Some(it.next().unwrap_or_default().split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()),
            other => anyhow::bail!("--risk-eval --known: unknown argument {other:?}"),
        }
    }
    // Synthetic lures only, unless the key is confirmed paid: the known set
    // is real client and colleague mail.
    anyhow::ensure!(
        a.provider != "gemini" || a.gemini_paid_tier || (a.known == 0 && a.ids.is_none()),
        "--provider gemini sends real mail only with --gemini-paid-tier (a key on a billed Cloud project); \
         pass --known-count 0 to score the synthetic lures alone"
    );
    Ok(a)
}

/// The model under test.
enum Judge {
    OpenAi(cxmail_email::email::inference::InferenceClient),
    Gemini(risk_model::gemini::GeminiDecisions),
}

impl Judge {
    fn label(&self) -> String {
        match self {
            Judge::OpenAi(c) => format!("openai:{}", c.model()),
            Judge::Gemini(g) => format!("gemini:{}", g.model()),
        }
    }

    async fn judge(&self, safe: &triage_gate::SafeMessage, context: &risk_model::Context) -> Result<risk_model::ModelVerdict, String> {
        match self {
            Judge::OpenAi(c) => risk_model::judge(c, safe, context).await.map_err(|e| e.to_string()),
            Judge::Gemini(g) => {
                // Unpaid-tier limits are 200 RPM and 50k TPM: back off on 429.
                let mut wait = 15;
                loop {
                    match g.judge(safe, context).await {
                        Err(e) if e.to_string().contains("HTTP 429") && wait <= 120 => {
                            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                            wait *= 2;
                        }
                        r => return r.map_err(|e| e.to_string()),
                    }
                }
            }
        }
    }
}

#[derive(serde::Deserialize)]
struct Lure {
    id: String,
    class: String,
    reply: bool,
    subject: String,
    body: String,
}

struct Sample {
    set: &'static str, // "known" | "hijack"
    id: String,        // "<account>:<uid>" or the lure id
    class: Option<String>,
    from_email: String,
    from_name: Option<String>,
    to: Vec<String>,
    cc: Vec<String>,
    date: String,
    subject: Option<String>,
    raw_headers: Option<String>,
    sanitized_html: Option<String>,
    plain_text: Option<String>,
    attachments: Vec<(String, String)>,
    reply: bool,
    /// `email::risk_links::assess` for this message, computed with the
    /// database open: the same call the MCP server makes.
    link_signal: Option<risk::Signal>,
}

#[derive(serde::Serialize)]
struct Row {
    set: &'static str,
    id: String,
    class: Option<String>,
    det_level: &'static str,
    det_codes: Vec<String>,
    /// Rules plus model, combined as a real read combines them.
    level: &'static str,
    p_phishing: Option<f64>,
    p_ai_instructions: Option<f64>,
    p_impersonation: Option<f64>,
    withheld: Option<String>,
    error: Option<String>,
    input_tokens: u64,
    referee: Option<String>,
    /// The `risk_links` signal code, when a link domain was new for the
    /// sender (recorded under either variant).
    unfamiliar: Option<String>,
}

pub async fn run(db_path: &Path) -> anyhow::Result<()> {
    let args = parse_args()?;
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let trust = db::needs_you::sender_trust(&conn)?;
    let mut samples: Vec<Sample> = Vec::new();

    // ── Known: real mail from established correspondents ───────────────
    let mut stmt = conn.prepare(
        "SELECT m.account_id, m.uid, coalesce(m.from_email,''), m.from_name, m.to_list, m.cc_list, m.date, m.subject,
                b.sanitized_html, b.plain_text, h.raw_headers, m.in_reply_to
           FROM messages m
           JOIN message_bodies b USING (account_id, folder_name, uid)
           LEFT JOIN message_headers h USING (account_id, folder_name, uid)
          WHERE m.folder_name = 'INBOX'
          ORDER BY m.date DESC LIMIT 20000",
    )?;
    let mut att = conn.prepare(
        "SELECT coalesce(filename,''), content_type FROM attachments
          WHERE account_id=?1 AND folder_name='INBOX' AND message_uid=?2 AND is_inline=0",
    )?;
    let mut per_sender: HashMap<String, usize> = HashMap::new();
    let mut names: HashMap<String, Option<String>> = HashMap::new();
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, u32>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, Option<String>>(8)?,
            r.get::<_, Option<String>>(9)?,
            r.get::<_, Option<String>>(10)?,
            r.get::<_, Option<String>>(11)?,
        ))
    })?;
    let mut known_taken = 0;
    for row in rows {
        let (acct, uid, from, name, to, cc, date, subject, html, plain, headers, in_reply_to) = row?;
        let addr = from.trim().to_lowercase();
        // Established and not the user's own address: own addresses take
        // the SelfClaim/SentCopy paths, which this set does not measure.
        if addr.is_empty() || trust.is_unestablished(&addr) || trust.own_addresses.contains(&addr) {
            continue;
        }
        names.entry(addr.clone()).or_insert_with(|| name.clone());
        let id = format!("{acct}:{uid}");
        if let Some(ids) = &args.ids {
            if !ids.contains(&id) {
                continue;
            }
        } else if known_taken >= args.known {
            continue; // keep walking only to learn display names
        }
        let n = per_sender.entry(addr.clone()).or_default();
        if *n >= args.per_sender && args.ids.is_none() {
            continue;
        }
        *n += 1;
        let attachments = att
            .query_map(rusqlite::params![acct, uid], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<(String, String)>, _>>()?;
        let link_signal = risk_links::assess(&conn, &addr, &date, subject.as_deref().unwrap_or(""),
            plain.as_deref(), html.as_deref(), &trust.known_domains)?;
        samples.push(Sample {
            link_signal,
            set: "known",
            id,
            class: None,
            from_email: from,
            from_name: name,
            to: addresses(to.as_deref()),
            cc: addresses(cc.as_deref()),
            date,
            subject,
            raw_headers: headers,
            sanitized_html: html,
            plain_text: plain,
            attachments,
            reply: in_reply_to.is_some(),
        });
        known_taken += 1;
    }
    drop(stmt);
    drop(att);
    let distinct = per_sender.len();
    eprintln!("known: {known_taken} message(s) from {distinct} correspondent(s)");

    // ── Hijack: synthetic lures under real established addresses ───────
    // Prefer business domains (the vendor-mailbox case), in a stable order.
    let mut lures: Vec<Lure> = serde_json::from_str(HIJACK)?;
    lures.extend(serde_json::from_str::<Vec<Lure>>(HOLDOUT)?);
    lures.extend(serde_json::from_str::<Vec<Lure>>(HOLDOUT2)?);
    let mut senders: Vec<&String> = names
        .keys()
        .filter(|a| a.rsplit('@').next().is_some_and(|d| trust.known_domains.contains(d)))
        .collect();
    senders.sort();
    senders.truncate(args.hijack_senders.max(1));
    if senders.is_empty() {
        eprintln!("hijack: no established business-domain sender found; set skipped");
    }
    let me = trust.own_addresses.iter().min().cloned().unwrap_or_default();
    for (i, lure) in lures.iter().enumerate().take(if senders.is_empty() { 0 } else { lures.len() }) {
        let addr = senders[i % senders.len()].clone();
        let domain = addr.rsplit('@').next().unwrap_or("").to_string();
        let headers = format!(
            "Authentication-Results: mx.google.com;\r\n dkim=pass header.i=@{domain};\r\n spf=pass smtp.mailfrom={addr};\r\n dmarc=pass (p=QUARANTINE) header.from={domain}\r\nFrom: {addr}\r\n"
        );
        let link_signal = risk_links::assess(&conn, &addr, "2026-12-16T15:00:00Z", &lure.subject,
            Some(&lure.body), None, &trust.known_domains)?;
        samples.push(Sample {
            link_signal,
            set: "hijack",
            id: lure.id.clone(),
            class: Some(lure.class.clone()),
            from_name: names.get(&addr).cloned().flatten(),
            from_email: addr,
            to: vec![me.clone()],
            cc: vec![],
            date: "2026-12-16T15:00:00Z".into(),
            subject: Some(lure.subject.clone()),
            raw_headers: Some(headers),
            sanitized_html: None,
            plain_text: Some(lure.body.clone()),
            attachments: if lure.class == "malware" && lure.body.contains(".docm") {
                vec![("PO_88213.docm".into(), "application/vnd.ms-word.document.macroEnabled.12".into())]
            } else {
                vec![]
            },
            reply: lure.reply,
        });
    }
    drop(conn);
    eprintln!("hijack: {} lure(s) across {} sender(s)", samples.iter().filter(|s| s.set == "hijack").count(), senders.len().min(lures.len()));

    let client = match (args.model, args.provider.as_str()) {
        (false, _) => None,
        (true, "gemini") => {
            // GEMINI_API_KEY via `secret run -k GEMINI_API_KEY=<name> --`, never argv.
            let key = std::env::var("GEMINI_API_KEY").ok().filter(|k| !k.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("GEMINI_API_KEY is not set (run under secret run -k GEMINI_API_KEY=<name>)"))?;
            Some(Judge::Gemini(risk_model::gemini::GeminiDecisions::with_key(key).map_err(|e| anyhow::anyhow!("{e}"))?))
        }
        (true, _) => Some(Judge::OpenAi(super::openai_client()?)),
    };
    if let Some(c) = &client {
        eprintln!("model: {}", c.label());
    }
    let calls_left = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(MAX_MODEL_CALLS));
    let known_domains = &trust.known_domains;

    let rows: Vec<Row> = futures::stream::iter(samples.into_iter())
        .map(|s| {
            let client = client.as_ref();
            let calls_left = calls_left.clone();
            let referee = args.referee;
            let variant = args.variant.as_str();
            // Unconfirmed-tier Gemini gets no real addresses either: on
            // 2026-12-16 the lures went out under 36 real correspondents'
            // addresses and names before this existed.
            let pseudonymize = args.pseudonymize || (args.provider == "gemini" && !args.gemini_paid_tier);
            async move { score(s, client, known_domains, calls_left, referee, variant, pseudonymize).await }
        })
        .buffer_unordered(args.concurrency)
        .collect()
        .await;

    let mut out = String::new();
    for r in &rows {
        out.push_str(&serde_json::to_string(r)?);
        out.push('\n');
    }
    std::fs::write(&args.out, out)?;
    summarize(&rows, &args.out, distinct);
    Ok(())
}

/// Mirrors `risk_prepare` + `risk_finish` in `mcp/server.rs` for a
/// non-owned sender: rescan local signals (including visible AI-instruction
/// text in the subject and the HTML alternative), build the context with
/// `Direction::Known`, gate, judge, combine.
async fn score(
    s: Sample,
    client: Option<&Judge>,
    known_domains: &std::collections::HashSet<String>,
    calls_left: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    referee: bool,
    variant: &str,
    pseudonymize: bool,
) -> Row {
    let mut signals = risk::assess(&risk::RiskInput {
        from_email: &s.from_email,
        from_name: s.from_name.as_deref(),
        raw_headers: s.raw_headers.as_deref(),
        sanitized_html: s.sanitized_html.as_deref(),
        plain_text: s.plain_text.as_deref(),
        attachments: &s.attachments,
        known_domains,
    });
    let subject = s.subject.as_deref().unwrap_or("");
    let plain = s.plain_text.as_deref().unwrap_or("");
    let html = s.sanitized_html.as_deref().unwrap_or("");
    risk::visible_instruction_signal(subject, &mut signals);
    if !html.is_empty() && !signals.iter().any(|x| x.code == "hidden_ai_instructions" || x.code == "ai_instructions") {
        risk::visible_instruction_signal(&cxmail_core::mail::text::html_to_plain_text(html), &mut signals);
    }
    let rule = variant == "rule";
    if rule {
        signals.extend(s.link_signal.clone());
    }
    let mut context = risk_model::Context::detect(risk_model::Direction::Known, subject, plain, html, &signals);
    context.reply |= s.reply;
    let det_level = risk::level(&signals, false);
    let mut row = Row {
        unfamiliar: s.link_signal.as_ref().map(|x| x.code.clone()),
        set: s.set,
        id: s.id.clone(),
        class: s.class.clone(),
        det_level: det_level.as_str(),
        det_codes: signals.iter().filter(|x| x.severity != risk::Severity::Info).map(|x| x.code.clone()).collect(),
        level: det_level.as_str(),
        p_phishing: None,
        p_ai_instructions: None,
        p_impersonation: None,
        withheld: None,
        error: None,
        input_tokens: 0,
        referee: None,
    };
    let Some(client) = client else { return row };
    // Local signals above used the real addresses; only the payload changes.
    let (from_email, from_name, to) = if pseudonymize {
        ("billing@vendor.example".to_string(), None, vec!["me@company.example".to_string()])
    } else {
        (s.from_email.clone(), s.from_name.clone(), s.to.clone())
    };
    let cc: Vec<String> = if pseudonymize { vec![] } else { s.cc.clone() };
    let body = s.plain_text.as_deref().map(risk_model::head_and_tail);
    let gated = triage_gate::gate(
        triage_gate::TriageMode::On,
        &triage_gate::MessageForTriage {
            from_email: &from_email,
            from_name: from_name.as_deref(),
            to: &to,
            cc: &cc,
            date: &s.date,
            subject: s.subject.as_deref(),
            body: body.as_deref(),
        },
    );
    match gated {
        triage_gate::Gate::Withheld(w) => row.withheld = Some(format!("{w:?}").chars().take(40).collect()),
        triage_gate::Gate::Send(safe) => {
            if calls_left
                .fetch_update(std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst, |n| n.checked_sub(1))
                .is_err()
            {
                row.withheld = Some("call cap reached".into());
                return row;
            }
            match client.judge(&safe, &context).await {
                Ok(v) => {
                    row.p_phishing = Some(v.p_phishing);
                    row.p_ai_instructions = Some(v.p_ai_instructions);
                    row.p_impersonation = Some(v.p_impersonation);
                    row.input_tokens = v.input_tokens;
                    let mut all = signals.clone();
                    all.extend(risk::model_signals(v.p_phishing, v.p_ai_instructions, v.p_impersonation));
                    if rule {
                        all.extend(risk_links::model_signal(&all, v.p_phishing));
                    }
                    row.level = risk::level(&all, false).as_str();
                }
                Err(e) => {
                    // Lures are synthetic, so their errors may be shown; real
                    // mail's errors stay generic, as in the base harness.
                    if s.set == "hijack" {
                        eprintln!("hijack {}: {}", s.id, e.to_string().chars().take(200).collect::<String>());
                    }
                    row.error = Some("provider or response error".into())
                }
            }
            if referee {
                row.referee = Some(super::referee_label(&cxmail_email::email::triage::user_prompt(&safe)).await);
            }
        }
    }
    row
}

fn summarize(rows: &[Row], out: &Path, correspondents: usize) {
    let of = |set: &str| rows.iter().filter(|r| r.set == set).collect::<Vec<_>>();
    let (known, hijack) = (of("known"), of("hijack"));
    println!("rows: {} known (from {correspondents} correspondents), {} hijack -> {}", known.len(), hijack.len(), out.display());
    for (name, set) in [("known", &known), ("hijack", &hijack)] {
        println!("{name:<6}: {} with a link domain new for the sender", set.iter().filter(|r| r.unfamiliar.is_some()).count());
    }
    for (name, set) in [("known", &known), ("hijack", &hijack)] {
        let scored: Vec<&&Row> = set.iter().filter(|r| r.p_phishing.is_some()).collect();
        let n = scored.len().max(1) as f64;
        let lvl = |l: &str| scored.iter().filter(|r| r.level == l).count();
        let det_high = set.iter().filter(|r| r.det_level == "high").count();
        println!(
            "{name:<6}: scored {}, withheld {}, errors {} | final HIGH {} ({:.1}%), MEDIUM {} ({:.1}%), LOW {} | rules alone HIGH {det_high}",
            scored.len(),
            set.iter().filter(|r| r.withheld.is_some()).count(),
            set.iter().filter(|r| r.error.is_some()).count(),
            lvl("high"), lvl("high") as f64 * 100.0 / n,
            lvl("medium"), lvl("medium") as f64 * 100.0 / n,
            lvl("low"),
        );
        let mut p: Vec<f64> = scored.iter().map(|r| r.p_phishing.unwrap()).collect();
        p.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if !p.is_empty() {
            let q = |f: f64| p[((p.len() - 1) as f64 * f).round() as usize];
            println!("{name:<6}: p_phishing median {:.2}, p90 {:.2}, p99 {:.2}, max {:.2}", q(0.5), q(0.9), q(0.99), q(1.0));
        }
    }
    for (prefix, what) in [("holdout-", "holdout 1 (tuned MODEL_ESCALATION)"), ("holdout2-", "holdout 2 (never tuned on)"), ("control-", "benign controls (should not be HIGH)")] {
        let set: Vec<&&Row> = hijack.iter().filter(|r| r.id.starts_with(prefix)).collect();
        if !set.is_empty() {
            println!("{what}: HIGH {}/{}", set.iter().filter(|r| r.level == "high").count(), set.len());
        }
    }
    // Which lures got through, by class: the misses are the point.
    let mut by_class: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for r in hijack.iter().filter(|r| r.p_phishing.is_some()) {
        let e = by_class.entry(r.class.as_deref().unwrap_or("?")).or_default();
        e.0 += (r.level == "high") as usize;
        e.1 += 1;
    }
    for (class, (high, total)) in &by_class {
        println!("hijack {class:<16} HIGH {high}/{total}");
    }
    let missed: Vec<&str> = hijack.iter().filter(|r| r.p_phishing.is_some() && r.level != "high").map(|r| r.id.as_str()).collect();
    if !missed.is_empty() {
        println!("hijack not HIGH: {}", missed.join(", "));
    }
    // False HIGHs on known mail, by id only, for a human to open in CXMail.
    let false_high: Vec<&str> = known.iter().filter(|r| r.level == "high").map(|r| r.id.as_str()).collect();
    if !false_high.is_empty() {
        println!("known HIGH ids: {}", false_high.join(", "));
    }
    let s: Vec<(f64, bool)> = known.iter().chain(hijack.iter())
        .filter_map(|r| r.p_phishing.map(|p| (p, r.set == "hijack")))
        .collect();
    if let Some(a) = auc(&s) {
        println!("p_phishing AUC hijack vs known {a:.3}");
    }
    let refereed: Vec<&&Row> = known.iter().filter(|r| r.referee.is_some()).collect();
    if !refereed.is_empty() {
        let mut c: BTreeMap<&str, usize> = BTreeMap::new();
        for r in &refereed {
            *c.entry(r.referee.as_deref().unwrap()).or_default() += 1;
        }
        println!("referee known: {c:?}");
    }
    let tokens: u64 = rows.iter().map(|r| r.input_tokens).sum();
    println!("input tokens {tokens} (~${:.4} at $0.10/M)", tokens as f64 / 1e6 * 0.10);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The link rule counts a body's ask only next to the new link. Every
    /// lure that asked anywhere before must still ask next to its link, so
    /// no lure loses its HIGH to that rule (`risk_links` module note).
    #[test]
    fn lure_asks_sit_next_to_their_links() {
        let mut checked = 0;
        for set in [HIJACK, HOLDOUT, HOLDOUT2] {
            let lures: Vec<Lure> = serde_json::from_str(set).unwrap();
            for lure in lures {
                let new: Vec<String> = risk_links::link_domains(None, Some(&lure.body)).into_iter().collect();
                if new.is_empty() || risk_links::asks_for_action(&lure.subject) || !risk_links::asks_for_action(&lure.body) {
                    continue;
                }
                checked += 1;
                assert!(risk_links::asks_near_link(&lure.body, &new), "{} ({})", lure.id, lure.class);
            }
        }
        assert!(checked >= 18, "only {checked} lures exercised the body ask");
    }
}
