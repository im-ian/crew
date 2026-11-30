use anyhow::bail;
use serde_json::Value;

use crate::protocol::{AskQuestion, ChoiceCard, ChoiceField, ChoiceOption, ChoiceQuestion, ChoiceState};

pub fn is_ask_tool(name: &str) -> bool {
    let lower = name.trim().replace('-', "_").to_ascii_lowercase();
    lower.ends_with("ask_user_question") || lower.ends_with("askuserquestion")
}

pub fn from_tool_detail(detail: &str) -> Option<ChoiceCard> {
    let raw = detail.trim();
    if raw.is_empty() {
        return None;
    }
    let v: Value = serde_json::from_str(raw).ok()?;
    from_value(&v)
}

pub fn split_from_text(text: &str) -> (String, Option<ChoiceCard>) {
    if let Some((rest, card)) = split_fence(text) {
        return (rest, Some(card));
    }
    if let Some((rest, card)) = split_lettered(text) {
        return (rest, Some(card));
    }
    (text.to_string(), None)
}

pub fn card_from_cli(
    question: &str,
    options: &[String],
    inputs: &[String],
    hint: Option<&str>,
) -> anyhow::Result<ChoiceCard> {
    card_from_asks(&[AskQuestion {
        question: question.to_string(),
        options: options.to_vec(),
        inputs: inputs.to_vec(),
        hint: hint.map(str::to_string),
        multi: false,
        images: Vec::new(),
        recommended: Vec::new(),
    }])
}

/// One card for every question `crew ask` was given, so the user answers them
/// together.
pub fn card_from_asks(asks: &[AskQuestion]) -> anyhow::Result<ChoiceCard> {
    if asks.is_empty() {
        bail!("ask needs a question");
    }
    let questions = asks
        .iter()
        .map(question_from_cli)
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(ChoiceCard {
        id: String::new(),
        questions,
        state: ChoiceState::Pending,
    })
}

fn question_from_cli(ask: &AskQuestion) -> anyhow::Result<ChoiceQuestion> {
    let question = ask.question.trim();
    if question.is_empty() {
        bail!("ask needs a question");
    }
    let mut opts = Vec::new();
    for (i, raw) in ask.options.iter().enumerate() {
        let Some(mut opt) = parse_cli_option(raw, i) else {
            bail!("ask option is empty");
        };
        opt.recommended |= ask.recommended.contains(&i);
        opts.push(opt);
    }
    let mut fields = Vec::new();
    for (i, raw) in ask.inputs.iter().enumerate() {
        let Some(field) = parse_cli_input(raw, i) else {
            bail!("ask input is empty");
        };
        fields.push(field);
    }
    if opts.len() == 1 {
        bail!("ask needs at least two --option values: {question}");
    }
    if opts.is_empty() && fields.is_empty() {
        bail!("ask needs --input or at least two --option values: {question}");
    }
    let hint = ask
        .hint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(ChoiceQuestion {
        images: Vec::new(),
        answer_images: Vec::new(),
        question: question.to_string(),
        header: None,
        hint,
        multi: ask.multi && !opts.is_empty(),
        options: opts,
        fields,
        selected: Vec::new(),
        other: String::new(),
    })
}

fn parse_cli_option(raw: &str, i: usize) -> Option<ChoiceOption> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let (label, description) = split_option_text(raw);
    if label.is_empty() {
        return None;
    }
    let (label, on_label) = take_recommended(label);
    let (description, on_desc) = match description {
        Some(d) => {
            let (d, on) = take_recommended(&d);
            (Some(d).filter(|d| !d.is_empty()), on)
        }
        None => (None, false),
    };
    Some(ChoiceOption {
        image: None,
        recommended: on_label || on_desc,
        id: letter_id(i),
        description: description.filter(|d| *d != label),
        label,
    })
}

/// How a bot writes a recommendation into an option's text. Only at its end:
/// a bracket in the middle is the bot's own words.
const RECOMMENDED: [&str; 4] = ["(추천)", "(권장)", "(recommended)", "[추천]"];

/// `text` without a recommendation mark at its end, and whether it had one.
/// Text that is nothing but the mark keeps it.
pub fn take_recommended(text: &str) -> (String, bool) {
    let t = text.trim_end();
    let lower = t.to_lowercase();
    for mark in RECOMMENDED {
        if lower.ends_with(mark) {
            let rest = t[..t.len() - mark.len()].trim_end();
            if !rest.is_empty() {
                return (rest.to_string(), true);
            }
        }
    }
    (text.trim().to_string(), false)
}

/// `Title: subtitle` and `Title — subtitle` are a label and a description.
/// A colon inside parentheses stays in the label, so `색 (전: #e6e6e6)` is one line.
fn split_option_text(raw: &str) -> (&str, Option<String>) {
    let (label, rest) = if let Some(i) = sep_outside_parens(raw, ": ") {
        (&raw[..i], &raw[i + ": ".len()..])
    } else if let Some(i) = sep_outside_parens(raw, " — ") {
        (&raw[..i], &raw[i + " — ".len()..])
    } else {
        return (raw, None);
    };
    let label = label.trim();
    let description = rest.trim();
    (
        label,
        Some(description.to_string()).filter(|s| !s.is_empty()),
    )
}

/// Where `sep` first stands outside any brackets: `( )`, `（ ）`, `[ ]`,
/// `「 」`, `『 』` and `【 】`. A closer with no opener is plain text.
fn sep_outside_parens(raw: &str, sep: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut i = 0;
    while i < raw.len() {
        let ch = raw[i..].chars().next()?;
        if depth == 0 && raw[i..].starts_with(sep) {
            return Some(i);
        }
        match ch {
            '(' | '（' | '[' | '「' | '『' | '【' => depth += 1,
            ')' | '）' | ']' | '」' | '』' | '】' if depth > 0 => depth -= 1,
            _ => {}
        }
        i += ch.len_utf8();
    }
    None
}

/// `raw` split at the first `sep` outside brackets, both sides trimmed.
fn split_outside_parens<'a>(raw: &'a str, sep: &str) -> Option<(&'a str, &'a str)> {
    let i = sep_outside_parens(raw, sep)?;
    Some((raw[..i].trim(), raw[i + sep.len()..].trim()))
}

fn parse_cli_input(raw: &str, i: usize) -> Option<ChoiceField> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    // `라벨: 값` and `라벨=값` prefill the field. Inside brackets a colon or
    // an equals sign is part of the label: `직접 적기(예: 4·10·18)` is one.
    let (label, value) = split_outside_parens(raw, ": ")
        .or_else(|| split_outside_parens(raw, "="))
        .unwrap_or((raw, ""));
    if label.is_empty() {
        return None;
    }
    Some(ChoiceField {
        id: field_id(i),
        label: label.to_string(),
        value: value.to_string(),
        secret: looks_secret(label),
    })
}

/// What a question the user left blank reads as to the bot, so it knows the
/// question was skipped rather than lost.
const NO_ANSWER: &str = "(no answer)";

pub fn format_answer(card: &ChoiceCard) -> String {
    format_answer_inner(card, false)
}

/// Same as [`format_answer`], but secret field values are replaced with dots.
pub fn format_answer_masked(card: &ChoiceCard) -> String {
    format_answer_inner(card, true)
}

fn format_answer_inner(card: &ChoiceCard, mask: bool) -> String {
    let mut lines = Vec::new();
    for q in &card.questions {
        let labels: Vec<String> = q
            .selected
            .iter()
            .filter_map(|id| q.options.iter().find(|o| &o.id == id).map(option_answer))
            .chain(Some(q.other.trim().to_string()).filter(|s| !s.is_empty()))
            .collect();
        let fields: Vec<String> = q
            .fields
            .iter()
            .filter(|f| !f.value.trim().is_empty())
            .map(|f| {
                let value = if mask && f.secret {
                    "••••••"
                } else {
                    f.value.as_str()
                };
                format!("{}: {}", f.label, value)
            })
            .collect();
        // The bot reads an attached photo by its path.
        let photos: Vec<&str> = q
            .answer_images
            .iter()
            .filter(|i| !i.path.is_empty())
            .map(|i| i.path.as_str())
            .collect();
        let attached = (!photos.is_empty()).then(|| format!("attached: {}", photos.join(", ")));
        if labels.is_empty() && fields.is_empty() {
            match attached {
                Some(a) => lines.push(format!("{} → {a}", q.question)),
                None => lines.push(format!("{} → {NO_ANSWER}", q.question)),
            }
            continue;
        }
        if fields.is_empty() {
            lines.push(format!("{} → {}", q.question, labels.join(", ")));
            lines.extend(attached);
            continue;
        }
        lines.push(q.question.clone());
        if !labels.is_empty() {
            lines.push(format!("→ {}", labels.join(", ")));
        }
        lines.extend(fields);
        lines.extend(attached);
    }
    lines.join("\n")
}

pub fn apply_answers(
    card: &mut ChoiceCard,
    answers: &[Vec<String>],
    values: &[Vec<String>],
    others: &[String],
    closed: bool,
) {
    if closed {
        card.state = ChoiceState::Closed;
        return;
    }
    for (i, q) in card.questions.iter_mut().enumerate() {
        let picked = answers.get(i).cloned().unwrap_or_default();
        q.selected = picked
            .into_iter()
            .filter(|id| q.options.iter().any(|o| &o.id == id))
            .collect();
        // Only a question with options has the "other" row.
        q.other = others
            .get(i)
            .map(|s| s.trim().to_string())
            .filter(|_| !q.options.is_empty())
            .unwrap_or_default();
        if !q.multi && !q.other.is_empty() {
            q.selected.clear();
        }
        if !q.multi && q.selected.len() > 1 {
            q.selected.truncate(1);
        }
        if let Some(vals) = values.get(i) {
            for (j, f) in q.fields.iter_mut().enumerate() {
                if let Some(v) = vals.get(j) {
                    f.value = v.clone();
                }
            }
        }
    }
    // Nothing on a card is required: what the user left blank goes back as
    // no answer, and the bot can ask again.
    card.state = ChoiceState::Answered;
}

/// Question + options as plain lines, for a peer who cannot click the card.
pub fn plain_text(card: &ChoiceCard) -> String {
    let mut out = String::new();
    for q in &card.questions {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&q.question);
        for (i, o) in q.options.iter().enumerate() {
            out.push('\n');
            out.push_str(&letter_id(i));
            out.push_str(". ");
            let body = o
                .description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(o.label.as_str());
            out.push_str(body);
        }
    }
    out
}

fn option_answer(o: &ChoiceOption) -> String {
    match o
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(d) if d != o.label => format!("{} — {}", o.label, d),
        _ => o.label.clone(),
    }
}

fn from_value(v: &Value) -> Option<ChoiceCard> {
    let questions = if let Some(arr) = v.get("questions").and_then(Value::as_array) {
        arr.clone()
    } else if v.get("question").is_some() {
        vec![v.clone()]
    } else {
        return None;
    };
    let parsed: Vec<ChoiceQuestion> = questions.iter().filter_map(parse_question).collect();
    if parsed.is_empty() {
        return None;
    }
    Some(ChoiceCard {
        id: String::new(),
        questions: parsed,
        state: ChoiceState::Pending,
    })
}

fn parse_question(v: &Value) -> Option<ChoiceQuestion> {
    let question = v
        .get("question")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if question.is_empty() {
        return None;
    }
    let header = v
        .get("header")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let hint = v
        .get("hint")
        .or_else(|| v.get("text"))
        .or_else(|| v.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let multi = v
        .get("multi_select")
        .or_else(|| v.get("multiSelect"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let options = v.get("options").and_then(Value::as_array);
    let mut out = Vec::new();
    if let Some(options) = options {
        for (i, opt) in options.iter().enumerate() {
            if let Some(o) = parse_json_option(opt, i) {
                out.push(o);
            }
        }
    }
    let fields = parse_fields(v);
    if out.len() < 2 && fields.is_empty() {
        return None;
    }
    Some(ChoiceQuestion {
        images: Vec::new(),
        answer_images: Vec::new(),
        question: question.to_string(),
        header,
        hint,
        options: out,
        fields,
        multi,
        selected: Vec::new(),
        other: String::new(),
    })
}

fn parse_fields(v: &Value) -> Vec<ChoiceField> {
    let arr = v
        .get("fields")
        .or_else(|| v.get("inputs"))
        .and_then(Value::as_array);
    let Some(arr) = arr else {
        return Vec::new();
    };
    arr.iter()
        .enumerate()
        .filter_map(|(i, f)| parse_json_field(f, i))
        .collect()
}

fn parse_json_field(v: &Value, i: usize) -> Option<ChoiceField> {
    if let Some(s) = v.as_str() {
        return parse_cli_input(s, i);
    }
    let label = v
        .get("label")
        .or_else(|| v.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if label.is_empty() {
        return None;
    }
    let value = v
        .get("value")
        .or_else(|| v.get("default"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let typed_secret = v
        .get("type")
        .and_then(Value::as_str)
        .map(|s| s.eq_ignore_ascii_case("password"))
        .unwrap_or(false);
    let secret = v.get("secret").and_then(Value::as_bool).unwrap_or(false)
        || typed_secret
        || looks_secret(label);
    Some(ChoiceField {
        id: field_id(i),
        label: label.to_string(),
        value,
        secret,
    })
}

fn parse_json_option(v: &Value, i: usize) -> Option<ChoiceOption> {
    if let Some(s) = v.as_str() {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let id = letter_id(i);
        let (s, recommended) = take_recommended(s);
        return Some(ChoiceOption {
            image: None,
            recommended,
            id: id.clone(),
            label: id,
            description: Some(s),
        });
    }
    let label = v.get("label").and_then(Value::as_str).unwrap_or("").trim();
    let description = v
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if label.is_empty() && description.is_none() {
        return None;
    }
    let (label, on_label) = take_recommended(label);
    let (description, on_desc) = match description {
        Some(d) => {
            let (d, on) = take_recommended(&d);
            (Some(d), on)
        }
        None => (None, false),
    };
    let label = if label.is_empty() { letter_id(i) } else { label };
    Some(ChoiceOption {
        image: None,
        recommended: on_label || on_desc,
        id: letter_id(i),
        label,
        description,
    })
}

fn letter_id(i: usize) -> String {
    if i < 26 {
        ((b'A' + i as u8) as char).to_string()
    } else {
        (i + 1).to_string()
    }
}

fn field_id(i: usize) -> String {
    format!("i{}", i + 1)
}

fn looks_secret(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    lower.contains("password")
        || lower.contains("passwd")
        || lower.contains("secret")
        || label.contains("비밀번호")
        || label.contains("비번")
}

fn split_fence(text: &str) -> Option<(String, ChoiceCard)> {
    let start = text.find("```crew-ask")?;
    let after = &text[start + "```crew-ask".len()..];
    let after = after.strip_prefix('\n').unwrap_or(after);
    let end = after.find("```")?;
    let body = after[..end].trim();
    let rest = format!(
        "{}\n{}",
        text[..start].trim_end(),
        after[end + 3..].trim_start()
    )
    .trim()
    .to_string();
    let card = if let Some(card) = from_tool_detail(body) {
        card
    } else {
        let (_, card) = split_lettered(body)?;
        card
    };
    Some((rest, card))
}

fn split_lettered(text: &str) -> Option<(String, ChoiceCard)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut end = lines.len();
    while end > 0 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    let mut opts = Vec::new();
    let mut i = end;
    while i > 0 {
        if let Some(opt) = parse_option_line(lines[i - 1]) {
            opts.push(opt);
            i -= 1;
        } else {
            break;
        }
    }
    opts.reverse();
    if opts.len() < 2 || !ids_consecutive(&opts) {
        return None;
    }
    let mut q_idx = i;
    while q_idx > 0 && lines[q_idx - 1].trim().is_empty() {
        q_idx -= 1;
    }
    if q_idx == 0 {
        return None;
    }
    let question = lines[q_idx - 1].trim();
    if question.is_empty() {
        return None;
    }
    let lettered = opts
        .iter()
        .all(|o| o.id.chars().all(|c| c.is_ascii_alphabetic()));
    let numbered = opts
        .iter()
        .all(|o| o.id.chars().all(|c| c.is_ascii_digit()));
    if !lettered && !numbered {
        return None;
    }
    if lettered && opts[0].id != "A" {
        return None;
    }
    if numbered && opts[0].id != "1" {
        return None;
    }
    if !looks_like_ask(question) {
        return None;
    }
    let rest = lines[..q_idx - 1].join("\n").trim().to_string();
    Some((
        rest,
        ChoiceCard {
            id: String::new(),
            questions: vec![ChoiceQuestion {
                images: Vec::new(),
                answer_images: Vec::new(),
                question: question.to_string(),
                header: None,
                hint: None,
                options: opts,
                fields: Vec::new(),
                multi: false,
                selected: Vec::new(),
                other: String::new(),
            }],
            state: ChoiceState::Pending,
        },
    ))
}

fn parse_option_line(line: &str) -> Option<ChoiceOption> {
    let t = line.trim();
    let t = t
        .strip_prefix("- ")
        .or_else(|| t.strip_prefix("* "))
        .unwrap_or(t)
        .trim();
    let bytes = t.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let (id, rest) = if bytes[0].is_ascii_alphabetic() {
        (t[..1].to_ascii_uppercase(), &t[1..])
    } else if bytes[0].is_ascii_digit() {
        let n = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
        if n == 0 || n > 2 {
            return None;
        }
        (t[..n].to_string(), &t[n..])
    } else {
        return None;
    };
    let rest = rest.trim_start();
    // Skip `:`; `key: value` lines are ordinary prose, not a picker.
    let rest = rest
        .strip_prefix('.')
        .or_else(|| rest.strip_prefix(')'))
        .or_else(|| rest.strip_prefix('、'))?;
    let (desc, recommended) = take_recommended(rest.trim());
    let description = if desc.is_empty() || desc == id {
        None
    } else {
        Some(desc)
    };
    Some(ChoiceOption {
        image: None,
        recommended,
        id: id.clone(),
        label: id,
        description,
    })
}

fn looks_like_ask(question: &str) -> bool {
    let q = question.trim();
    if q.is_empty() {
        return false;
    }
    let lower = q.to_ascii_lowercase();
    [
        "which", "pick", "choose", "select", "option", "고르", "어느", "어떤", "선택", "골라",
    ]
    .iter()
    .any(|h| lower.contains(h) || q.contains(h))
}

fn ids_consecutive(opts: &[ChoiceOption]) -> bool {
    if opts.len() < 2 {
        return false;
    }
    if opts
        .iter()
        .all(|o| o.id.len() == 1 && o.id.chars().all(|c| c.is_ascii_alphabetic()))
    {
        let start = opts[0].id.as_bytes()[0];
        return opts
            .iter()
            .enumerate()
            .all(|(i, o)| o.id.as_bytes()[0] == start.wrapping_add(i as u8));
    }
    if opts
        .iter()
        .all(|o| o.id.chars().all(|c| c.is_ascii_digit()))
    {
        let Ok(start) = opts[0].id.parse::<usize>() else {
            return false;
        };
        return opts
            .iter()
            .enumerate()
            .all(|(i, o)| o.id.parse::<usize>().ok() == Some(start + i));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recommendation_at_the_end_of_an_option_becomes_a_mark() {
        assert_eq!(take_recommended("사월 호텔 (추천)"), ("사월 호텔".into(), true));
        assert_eq!(take_recommended("Blue-green (Recommended) "), ("Blue-green".into(), true));
        assert_eq!(take_recommended("머지 [추천]"), ("머지".into(), true));
        assert_eq!(take_recommended("보류(권장)"), ("보류".into(), true));
        // In the middle it is the bot's own words; alone it stays a label.
        assert_eq!(take_recommended("(추천) 안 받은 것"), ("(추천) 안 받은 것".into(), false));
        assert_eq!(take_recommended("(추천)"), ("(추천)".into(), false));

        let card = card_from_asks(&[AskQuestion {
            question: "머지할까요?".into(),
            options: vec!["머지: CI 통과 (추천)".into(), "보류 (추천): 다음 주".into(), "닫기".into()],
            recommended: vec![2],
            ..AskQuestion::default()
        }])
        .unwrap();
        let o = &card.questions[0].options;
        assert_eq!((o[0].label.as_str(), o[0].description.as_deref(), o[0].recommended), ("머지", Some("CI 통과"), true));
        assert_eq!((o[1].label.as_str(), o[1].description.as_deref(), o[1].recommended), ("보류", Some("다음 주"), true));
        assert!(o[2].recommended, "--recommended");

        // The bot gets its options back without the mark.
        let mut card = card;
        apply_answers(&mut card, &[vec!["A".into()]], &[], &[], false);
        assert_eq!(format_answer(&card), "머지할까요? → 머지 — CI 통과");
    }

    #[test]
    fn a_tool_or_typed_card_marks_its_recommendation_too() {
        let v: Value = serde_json::json!({"questions": [{"question": "Q?", "options": [{"label": "A안 (추천)", "description": "빠름"}, {"label": "B안"}]}]});
        let card = from_value(&v).unwrap();
        assert!(card.questions[0].options[0].recommended && card.questions[0].options[0].label == "A안");
        assert!(!card.questions[0].options[1].recommended);
        let o = parse_option_line("B. 다시 시작 (recommended)").unwrap();
        assert!(o.recommended && o.description.as_deref() == Some("다시 시작"));
    }

    #[test]
    fn an_attached_photo_goes_to_the_bot_by_its_path() {
        let photo = |p: &str| crate::protocol::ChoiceImage { path: p.into(), ..Default::default() };
        let mut card = card_from_cli("어느 쪽?", &["A".into(), "B".into()], &[], None).unwrap();
        apply_answers(&mut card, &[], &[], &["이걸로".into()], false);
        card.questions[0].answer_images = vec![photo("/h/uploads/asks/1/1.png"), photo("/h/uploads/asks/1/2.jpg")];
        assert_eq!(
            format_answer(&card),
            "어느 쪽? → 이걸로\nattached: /h/uploads/asks/1/1.png, /h/uploads/asks/1/2.jpg"
        );
        // A photo alone is an answer.
        let mut only = card_from_cli("사진?", &["A".into(), "B".into()], &[], None).unwrap();
        apply_answers(&mut only, &[], &[], &[], false);
        only.questions[0].answer_images = vec![photo("/h/x.png")];
        assert_eq!(format_answer(&only), "사진? → attached: /h/x.png");
    }

    #[test]
    fn grok_tool_payload() {
        let card = from_tool_detail(
            r#"{"questions":[{"question":"어느 쪽을 고를래?","header":"Pick","options":[{"label":"A","description":"A"},{"label":"B","description":"B"},{"label":"C","description":"C"}]}]}"#,
        )
        .expect("card");
        assert_eq!(card.questions.len(), 1);
        assert_eq!(card.questions[0].question, "어느 쪽을 고를래?");
        assert_eq!(card.questions[0].options.len(), 3);
        assert_eq!(card.questions[0].options[2].id, "C");
    }

    #[test]
    fn claude_tool_payload_and_multi() {
        let card = from_tool_detail(
            r#"{"questions":[{"question":"Which?","options":[{"label":"Ship it","description":"merge now"},{"label":"Wait"}],"multiSelect":true}]}"#,
        )
        .expect("card");
        assert!(card.questions[0].multi);
        assert_eq!(card.questions[0].options[0].label, "Ship it");
    }

    #[test]
    fn lettered_list_strips_the_question() {
        let (rest, card) = split_from_text(
            "이렇게 A / B / C 고를 수 있어.\n\n어느 쪽을 고를래?\nA. A\nB. B\nC. C\n",
        );
        let card = card.expect("card");
        assert_eq!(rest, "이렇게 A / B / C 고를 수 있어.");
        assert_eq!(card.questions[0].question, "어느 쪽을 고를래?");
        assert_eq!(
            card.questions[0]
                .options
                .iter()
                .map(|o| o.id.as_str())
                .collect::<Vec<_>>(),
            ["A", "B", "C"]
        );
    }

    #[test]
    fn numbered_steps_without_a_question_are_not_a_picker() {
        let (rest, card) = split_from_text("Do this:\n1. clone\n2. build\n3. test\n");
        assert!(card.is_none(), "{rest}");
    }

    #[test]
    fn numbered_options_after_a_question_are_a_picker() {
        let (_, card) = split_from_text("Which one?\n1. red\n2. blue\n");
        let card = card.expect("card");
        assert_eq!(
            card.questions[0].options[1].description.as_deref(),
            Some("blue")
        );
    }

    #[test]
    fn a_question_plus_numbered_steps_is_not_a_picker() {
        let (_, card) = split_from_text("Did you see the error?\n1. clone\n2. build\n3. test\n");
        assert!(card.is_none());
    }

    #[test]
    fn lettered_key_value_lines_are_not_a_picker() {
        let (_, card) = split_from_text("Done:\n- x: 3\n- y: 4\n");
        assert!(card.is_none());
        let (_, card) = split_from_text("Files changed:\nA. src/a.rs\nB. src/b.rs\n");
        assert!(card.is_none());
    }

    #[test]
    fn an_unknown_pick_goes_back_as_no_answer() {
        let mut card = from_tool_detail(
            r#"{"question":"어느 쪽을 고를래?","options":[{"label":"A"},{"label":"B"}]}"#,
        )
        .unwrap();
        apply_answers(&mut card, &[vec!["nope".into()]], &[], &[], false);
        assert_eq!(card.state, ChoiceState::Answered);
        assert!(card.questions[0].selected.is_empty());
        assert_eq!(format_answer(&card), "어느 쪽을 고를래? → (no answer)");
    }

    #[test]
    fn fence_json() {
        let (rest, card) = split_from_text(
            "pick below\n\n```crew-ask\n{\"question\":\"Side?\",\"options\":[\"left\",\"right\"]}\n```\n",
        );
        let card = card.expect("card");
        assert_eq!(rest, "pick below");
        assert_eq!(card.questions[0].question, "Side?");
        assert_eq!(card.questions[0].options.len(), 2);
    }

    #[test]
    fn fence_json_fields() {
        let (rest, card) = split_from_text(
            "fill in\n\n```crew-ask\n{\"question\":\"로그인\",\"fields\":[\"아이디\",\"비밀번호\"]}\n```\n",
        );
        let card = card.expect("card");
        assert_eq!(rest, "fill in");
        assert!(card.questions[0].options.is_empty());
        assert_eq!(card.questions[0].fields[0].label, "아이디");
        assert!(card.questions[0].fields[1].secret);
    }

    #[test]
    fn format_and_apply() {
        let mut card = from_tool_detail(
            r#"{"question":"어느 쪽을 고를래?","options":[{"label":"A"},{"label":"B"},{"label":"C"}]}"#,
        )
        .unwrap();
        apply_answers(&mut card, &[vec!["C".into()]], &[], &[], false);
        assert_eq!(card.state, ChoiceState::Answered);
        assert_eq!(format_answer(&card), "어느 쪽을 고를래? → C");
        apply_answers(&mut card, &[], &[], &[], true);
        assert_eq!(card.state, ChoiceState::Closed);
    }

    #[test]
    fn typed_other_answers_a_single_pick() {
        let mut card = from_tool_detail(
            r#"{"question":"어느 쪽을 고를래?","options":[{"label":"A"},{"label":"B"}]}"#,
        )
        .unwrap();
        apply_answers(&mut card, &[vec!["A".into()]], &[], &["  직접 쓴 답 ".into()], false);
        assert_eq!(card.state, ChoiceState::Answered);
        assert!(card.questions[0].selected.is_empty());
        assert_eq!(card.questions[0].other, "직접 쓴 답");
        assert_eq!(format_answer(&card), "어느 쪽을 고를래? → 직접 쓴 답");
    }

    #[test]
    fn typed_other_sits_beside_a_multi_pick() {
        let mut card = from_tool_detail(
            r#"{"question":"뭘 넣을까?","multi_select":true,"options":[{"label":"A"},{"label":"B"}]}"#,
        )
        .unwrap();
        apply_answers(&mut card, &[vec!["B".into()]], &[], &["C도".into()], false);
        assert_eq!(card.state, ChoiceState::Answered);
        assert_eq!(format_answer(&card), "뭘 넣을까? → B, C도");
    }

    #[test]
    fn blank_other_is_no_answer() {
        let mut card = from_tool_detail(
            r#"{"question":"어느 쪽?","options":[{"label":"A"},{"label":"B"}]}"#,
        )
        .unwrap();
        apply_answers(&mut card, &[], &[], &["   ".into()], false);
        assert_eq!(card.state, ChoiceState::Answered);
        assert_eq!(format_answer(&card), "어느 쪽? → (no answer)");
    }

    #[test]
    fn ask_tool_names() {
        assert!(is_ask_tool("ask_user_question"));
        assert!(is_ask_tool("AskUserQuestion"));
        assert!(is_ask_tool("ask-user-question"));
        assert!(is_ask_tool("mcp__foo__AskUserQuestion"));
        assert!(!is_ask_tool("Read"));
    }

    #[test]
    fn cli_question_and_options() {
        let card = card_from_cli(
            "어느 쪽을 고를래?",
            &["A".into(), "B: wait".into(), "Ship it: merge now".into()],
            &[],
            None,
        )
        .unwrap();
        assert_eq!(card.questions[0].question, "어느 쪽을 고를래?");
        assert_eq!(card.questions[0].options[0].label, "A");
        assert_eq!(
            card.questions[0].options[1].description.as_deref(),
            Some("wait")
        );
        assert_eq!(card.questions[0].options[2].label, "Ship it");
        assert_eq!(
            card.questions[0].options[2].description.as_deref(),
            Some("merge now")
        );
        assert!(card_from_cli("Q", &["only-one".into()], &[], None).is_err());
        assert!(card_from_cli("Q", &["only-one".into()], &["아이디".into()], None).is_err());
        assert!(card_from_cli("", &["A".into(), "B".into()], &[], None).is_err());
    }

    #[test]
    fn colon_inside_parentheses_stays_in_the_label() {
        let card = card_from_cli(
            "어디까지 롤백할까요?",
            &[
                "방금 그룹 색만 (전: #e6e6e6)".into(),
                "Login (prod): use the new host".into(),
            ],
            &[],
            None,
        )
        .unwrap();
        let opts = &card.questions[0].options;
        assert_eq!(opts[0].label, "방금 그룹 색만 (전: #e6e6e6)");
        assert!(opts[0].description.is_none());
        assert_eq!(opts[1].label, "Login (prod)");
        assert_eq!(opts[1].description.as_deref(), Some("use the new host"));
    }

    #[test]
    fn cli_inputs_without_options() {
        let card = card_from_cli(
            "로그인",
            &[],
            &[
                "아이디: jtfliverecovery".into(),
                "비밀번호=ChangeMe123!".into(),
            ],
            Some("이 계정으로 로그인해주세요."),
        )
        .unwrap();
        let q = &card.questions[0];
        assert_eq!(q.question, "로그인");
        assert_eq!(q.hint.as_deref(), Some("이 계정으로 로그인해주세요."));
        assert!(q.options.is_empty());
        assert_eq!(q.fields.len(), 2);
        assert_eq!(q.fields[0].label, "아이디");
        assert_eq!(q.fields[0].value, "jtfliverecovery");
        assert!(!q.fields[0].secret);
        assert_eq!(q.fields[1].label, "비밀번호");
        assert_eq!(q.fields[1].value, "ChangeMe123!");
        assert!(q.fields[1].secret);
        assert!(card_from_cli("Q", &[], &[], None).is_err());
        assert!(card_from_cli("Q", &[], &["".into()], None).is_err());
    }

    /// A colon or an equals sign inside brackets is part of the label: the
    /// field `직접 적기(예: 4·10·18)` showed the label `직접 적기(예` with
    /// `4·10·18)` already typed in.
    #[test]
    fn cli_input_labels_keep_what_is_in_brackets() {
        let field = |raw: &str| parse_cli_input(raw, 0).unwrap();
        let f = field("직접 적기(예: 4·10·18)");
        assert_eq!((f.label.as_str(), f.value.as_str()), ("직접 적기(예: 4·10·18)", ""));
        for raw in ["범위（예: 1-5）", "형식 [예: YYYY-MM-DD]", "값「키: 값」", "a(b=c)", "옵션【x=1】"] {
            let f = field(raw);
            assert_eq!((f.label.as_str(), f.value.as_str()), (raw, ""), "{raw}");
        }
        // Outside the brackets they still split off a value.
        let f = field("기간(일): 7");
        assert_eq!((f.label.as_str(), f.value.as_str()), ("기간(일)", "7"));
        let f = field("범위(예: 1-5)=3");
        assert_eq!((f.label.as_str(), f.value.as_str()), ("범위(예: 1-5)", "3"));
        let f = field("토큰(API)=abc=def");
        assert_eq!((f.label.as_str(), f.value.as_str()), ("토큰(API)", "abc=def"));
        // A closer with no opener is text, and does not hide a later split.
        let f = field("1) 이름: 대호");
        assert_eq!((f.label.as_str(), f.value.as_str()), ("1) 이름", "대호"));
        // A label alone, and a secret label, as before.
        let f = field("이메일");
        assert_eq!((f.label.as_str(), f.value.as_str(), f.secret), ("이메일", "", false));
        let f = field("비밀번호(8자 이상: 영문·숫자)");
        assert_eq!(f.value, "");
        assert!(f.secret);
        let f = field("DB password (prod): hunter2");
        assert_eq!((f.label.as_str(), f.value.as_str(), f.secret), ("DB password (prod)", "hunter2", true));
        assert!(parse_cli_input("(예: 1)", 0).is_some());
        assert!(parse_cli_input(": 값만", 0).is_none());
    }

    #[test]
    fn option_labels_keep_square_and_corner_brackets() {
        assert_eq!(split_option_text("형식 [예: A]: 설명"), ("형식 [예: A]", Some("설명".to_string())));
        assert_eq!(split_option_text("값「키: 값」"), ("값「키: 값」", None));
    }

    #[test]
    fn many_cli_questions_are_one_card_answered_together() {
        let ask = |q: &str, options: &[&str], multi: bool| AskQuestion {
            question: q.into(),
            options: options.iter().map(|s| s.to_string()).collect(),
            multi,
            ..AskQuestion::default()
        };
        let mut card = card_from_asks(&[
            ask("머지해도 될까요?", &["네", "아니요"], false),
            ask("어느 스키마?", &["48", "36", "56"], true),
            AskQuestion {
                question: "브랜치 이름".into(),
                inputs: vec!["이름".into()],
                multi: true,
                ..AskQuestion::default()
            },
        ])
        .unwrap();
        assert_eq!(card.questions.len(), 3);
        assert!(!card.questions[0].multi);
        assert!(card.questions[1].multi);
        assert!(!card.questions[2].multi, "a form has nothing to pick");

        // Skipped questions go back as no answer.
        let mut partial = card.clone();
        apply_answers(&mut partial, &[vec!["A".into()]], &[], &[], false);
        assert_eq!(partial.state, ChoiceState::Answered);
        assert_eq!(
            format_answer(&partial),
            "머지해도 될까요? → 네\n어느 스키마? → (no answer)\n브랜치 이름 → (no answer)"
        );
        apply_answers(
            &mut card,
            &[vec!["A".into()], vec!["A".into(), "C".into()], vec![]],
            &[vec![], vec![], vec!["main".into()]],
            &[],
            false,
        );
        assert_eq!(card.state, ChoiceState::Answered);
        assert_eq!(
            format_answer(&card),
            "머지해도 될까요? → 네\n어느 스키마? → 48, 56\n브랜치 이름\n이름: main"
        );

        let err = card_from_asks(&[
            ask("머지해도 될까요?", &["네", "아니요"], false),
            ask("어느 스키마?", &["48"], false),
        ])
        .unwrap_err();
        assert!(err.to_string().contains("어느 스키마?"), "{err}");
        assert!(card_from_asks(&[]).is_err());
    }

    #[test]
    fn tool_payload_with_fields() {
        let card = from_tool_detail(
            r#"{"question":"로그인","hint":"Empty 계정으로 로그인해주세요.","fields":[{"label":"아이디","value":"jtfliverecovery"},{"label":"비밀번호","type":"password"}]}"#,
        )
        .expect("card");
        assert!(card.questions[0].options.is_empty());
        assert_eq!(card.questions[0].fields.len(), 2);
        assert_eq!(
            card.questions[0].hint.as_deref(),
            Some("Empty 계정으로 로그인해주세요.")
        );
        assert!(card.questions[0].fields[1].secret);
        let mut card = card;
        apply_answers(
            &mut card,
            &[],
            &[vec!["user".into(), "secret".into()]],
            &[],
            false,
        );
        assert_eq!(card.state, ChoiceState::Answered);
        assert_eq!(
            format_answer(&card),
            "로그인\n아이디: user\n비밀번호: secret"
        );
    }

    #[test]
    fn a_blank_answer_still_goes_back() {
        let mut card =
            from_tool_detail(r#"{"question":"이름","inputs":[{"label":"이름"}]}"#).unwrap();
        apply_answers(&mut card, &[], &[vec!["".into()]], &[], false);
        assert_eq!(card.state, ChoiceState::Answered);
        assert_eq!(format_answer(&card), "이름 → (no answer)");

        let mut card =
            from_tool_detail(r#"{"question":"이름","inputs":[{"label":"이름"}]}"#).unwrap();
        apply_answers(&mut card, &[], &[vec!["Ada".into()]], &[], false);
        assert_eq!(format_answer(&card), "이름\n이름: Ada");
    }

    #[test]
    fn an_older_required_flag_is_ignored() {
        let card =
            from_tool_detail(r#"{"question":"메모","fields":[{"label":"메모","required":true}]}"#)
                .unwrap();
        let line = serde_json::to_string(&card).unwrap();
        assert!(!line.contains("required"));
        let old = r#"{"id":"a","label":"메모","required":true}"#;
        let field: ChoiceField = serde_json::from_str(old).unwrap();
        assert_eq!(field.label, "메모");
    }

    #[test]
    fn masked_answer_hides_secret_values() {
        let mut card = from_tool_detail(
            r#"{"question":"로그인","fields":[{"label":"아이디","value":"ada"},{"label":"비밀번호","type":"password","value":"s3cret"}]}"#,
        )
        .unwrap();
        apply_answers(
            &mut card,
            &[],
            &[vec!["ada".into(), "s3cret".into()]],
            &[],
            false,
        );
        assert_eq!(
            format_answer(&card),
            "로그인\n아이디: ada\n비밀번호: s3cret"
        );
        assert_eq!(
            format_answer_masked(&card),
            "로그인\n아이디: ada\n비밀번호: ••••••"
        );
    }
}
