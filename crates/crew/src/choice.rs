use anyhow::bail;
use serde_json::Value;

use crate::protocol::{
    AskQuestion, ChoiceCard, ChoiceField, ChoiceOption, ChoiceQuestion, ChoiceState, FieldKind, InputSpec,
    OptionField,
};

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
        ..AskQuestion::default()
    }])
}

/// One card for every question `crew ask` was given, so the user answers them
/// together.
pub fn card_from_asks(asks: &[AskQuestion]) -> anyhow::Result<ChoiceCard> {
    if asks.is_empty() {
        bail!("ask needs a question");
    }
    let mut questions = asks
        .iter()
        .map(question_from_cli)
        .collect::<anyhow::Result<Vec<_>>>()?;
    for i in 0..questions.len() {
        let (earlier, rest) = questions.split_at_mut(i);
        for c in &mut rest[0].when {
            c.any = condition_labels(earlier, &asks[..i], c.q, &c.any)
                .map_err(|why| anyhow::anyhow!("ask --if on question {}: {why}", i + 1))?;
        }
    }
    Ok(ChoiceCard {
        id: String::new(),
        questions,
        state: ChoiceState::Pending,
        closed_by_bot: None,
        title: None,
        about: None,
        delivery: None,
        held_until: None,
        hold_ms: None,
        answer_row: None,
        snoozed_until: None,
        resurfaced: false,
        handed_to: None,
        handed_note: None,
        answered_by: None,
        declined: None,
        crew_only: false,
        closed_by_user: false,
        close_row: None,
        account: None,
        routed: None,
        for_bot: None,
    })
}

pub(crate) fn question_from_cli(ask: &AskQuestion) -> anyhow::Result<ChoiceQuestion> {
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
        opt.exclusive = ask.exclusive.contains(&i);
        opts.push(opt);
    }
    for f in &ask.option_fields {
        let (key, value) = (f.key.trim(), f.value.trim());
        let Some(opt) = opts.get_mut(f.option) else {
            bail!("ask --field {key} is on no option: {question}");
        };
        if key.is_empty() || value.is_empty() {
            bail!("ask --field on {} needs key=value", opt.label);
        }
        if opt.fields.iter().any(|o| o.key == key) {
            bail!("ask option {} takes one --field {key}", opt.label);
        }
        opt.fields.push(OptionField { key: key.to_string(), value: value.to_string() });
    }
    let mut fields = Vec::new();
    for (i, raw) in ask.inputs.iter().enumerate() {
        let Some(mut field) = parse_cli_input(raw, i) else {
            bail!("ask input is empty");
        };
        let spec = ask.input_specs.get(i).cloned().unwrap_or_default();
        if let Err(why) = check_input(&spec) {
            bail!("ask input {}: {why}", field.label);
        }
        // A secret is typed text: a date or a number is never masked.
        field.secret &= spec.kind.is_text();
        field.spec = spec;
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
        optional: ask.optional,
        // Checked against the earlier questions by `card_from_asks`.
        when: ask.when.clone(),
        question: question.to_string(),
        header: None,
        hint,
        multi: ask.multi && !opts.is_empty(),
        options: opts,
        fields,
        selected: Vec::new(),
        other: String::new(),
        spawn_picks: Vec::new(),
        spawn_facts: None,
    })
}

/// The labels `any` names among the options of question `q`, as the card
/// shows them: `--if` may name an option by its label or by all it was typed as.
fn condition_labels(
    earlier: &[ChoiceQuestion],
    asks: &[AskQuestion],
    q: usize,
    any: &[String],
) -> Result<Vec<String>, String> {
    let Some(then) = earlier.get(q) else {
        return Err(format!("{} is not an earlier question", q + 1));
    };
    if then.options.is_empty() {
        return Err(format!("question {} has no --option to follow", q + 1));
    }
    let mut labels: Vec<String> = Vec::new();
    for want in any.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
        let found = then
            .options
            .iter()
            .zip(&asks[q].options)
            .find(|(o, raw)| o.label == want || raw.trim() == want);
        let Some((o, _)) = found else {
            return Err(format!("{want} is not an option of question {}", q + 1));
        };
        if !labels.contains(&o.label) {
            labels.push(o.label.clone());
        }
    }
    if labels.is_empty() {
        return Err("it names no option".into());
    }
    Ok(labels)
}

/// The label a `crew ask --option` shows: its text before `: ` or ` — `,
/// without a recommendation mark.
pub fn option_label(raw: &str) -> Option<String> {
    parse_cli_option(raw, 0).map(|o| o.label)
}

/// Which questions are on the user's path: one with `--if` conditions only
/// when each names an earlier question that is itself on the path and has
/// one of its options picked. In order, so a chain follows from its start.
pub fn shown_questions(questions: &[ChoiceQuestion]) -> Vec<bool> {
    let mut shown: Vec<bool> = Vec::with_capacity(questions.len());
    for q in questions {
        let holds = q.when.iter().all(|c| {
            let Some(then) = questions.get(c.q).filter(|_| shown.get(c.q).copied().unwrap_or(false)) else {
                return false;
            };
            then.selected
                .iter()
                .filter_map(|id| then.options.iter().find(|o| &o.id == id))
                .any(|o| c.any.contains(&o.label))
        });
        shown.push(holds);
    }
    shown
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
        fields: Vec::new(),
        recommended: on_label || on_desc,
        exclusive: false,
        id: letter_id(i),
        description: description.filter(|d| *d != label),
        label,
        spawn: None,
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
        spec: InputSpec::default(),
    })
}

/// What a question the user left blank reads as to the bot, so it knows the
/// question was skipped rather than lost. A required input left empty beside
/// something else that was filled uses the same words.
const NO_ANSWER: &str = "(답 없음)";

/// What a question or input the bot let the user leave empty (`--optional`)
/// Whether an input may stay empty. Marked `--required` or `--optional`, as
/// marked. Unmarked, an input beside options is extra (the pick answers the
/// question) and may stay empty; one on a question with no options is the
/// answer, so it has to be filled. Older cards, made before `required`, read
/// the same way.
pub fn field_optional(q: &ChoiceQuestion, f: &ChoiceField) -> bool {
    if f.spec.required {
        return false;
    }
    f.spec.optional || !q.options.is_empty()
}

/// reads as when they did.
const LEFT_EMPTY: &str = "(비움)";

pub fn format_answer(card: &ChoiceCard) -> String {
    format_answer_inner(card, false)
}

/// Same as [`format_answer`], but secret field values are replaced with dots.
pub fn format_answer_masked(card: &ChoiceCard) -> String {
    format_answer_inner(card, true)
}

fn format_answer_inner(card: &ChoiceCard, mask: bool) -> String {
    let mut lines = Vec::new();
    let shown = shown_questions(&card.questions);
    // A question off the user's path was not asked: the bot does not read it.
    for (q, _) in card.questions.iter().zip(&shown).filter(|(_, on)| **on) {
        let labels: Vec<String> = q
            .selected
            .iter()
            .filter_map(|id| q.options.iter().find(|o| &o.id == id).map(option_answer))
            .chain(Some(q.other.trim().to_string()).filter(|s| !s.is_empty()))
            .collect();
        let filled = q.fields.iter().any(|f| !f.value.trim().is_empty());
        // An empty input is said only beside something else that was answered.
        // Optional reads as left empty. Required reads as no answer, so a send
        // that skipped it is not a silent drop. A question with nothing filled
        // at all stays one line (`→ (답 없음)`).
        let fields: Vec<String> = q
            .fields
            .iter()
            .filter(|f| {
                if !f.value.trim().is_empty() {
                    return true;
                }
                if field_optional(q, f) {
                    return filled;
                }
                filled || !labels.is_empty()
            })
            .flat_map(|f| match f.value.trim().is_empty() {
                true => {
                    let mark = if field_optional(q, f) { LEFT_EMPTY } else { NO_ANSWER };
                    vec![format!("{}: {mark}", f.label)]
                }
                false => field_answer(f, mask),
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
            // A form whose every input may stay empty may stay empty too.
            let optional = q.optional
                || (q.options.is_empty() && !q.fields.is_empty() && q.fields.iter().all(|f| field_optional(q, f)));
            match attached {
                Some(a) => lines.push(format!("{} → {a}", q.question)),
                None if optional => lines.push(format!("{} → {LEFT_EMPTY}", q.question)),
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

/// One field's answer as lines for the bot: `label: value` on one line, or
/// `label:` with the value's lines under it, indented by two spaces. An order
/// is numbered, and a file reads as `attached: <path>` like an attached photo.
fn field_answer(f: &ChoiceField, mask: bool) -> Vec<String> {
    if mask && f.secret {
        return vec![format!("{}: ••••••", f.label)];
    }
    let rows: Vec<&str> = f.value.trim().lines().map(str::trim_end).collect();
    let under = |rows: Vec<String>| {
        std::iter::once(format!("{}:", f.label))
            .chain(rows.into_iter().map(|r| format!("  {r}").trim_end().to_string()))
            .collect()
    };
    let filled = || rows.iter().map(|r| r.trim()).filter(|r| !r.is_empty());
    match f.spec.kind {
        FieldKind::Order => under(filled().enumerate().map(|(i, r)| format!("{}. {r}", i + 1)).collect()),
        FieldKind::File => {
            let paths: Vec<String> = filled().map(|p| format!("attached: {p}")).collect();
            match paths.as_slice() {
                [one] => vec![format!("{}: {one}", f.label)],
                _ => under(paths),
            }
        }
        _ => match rows.as_slice() {
            [one] => vec![format!("{}: {one}", f.label)],
            _ => under(rows.iter().map(|r| r.to_string()).collect()),
        },
    }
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
                    f.value = typed_answer(&f.spec, v);
                }
            }
        }
    }
    // An answer to a question off the user's path is left over from a pick
    // they changed, and goes nowhere.
    let shown = shown_questions(&card.questions);
    for (q, _) in card.questions.iter_mut().zip(shown).filter(|(_, on)| !on) {
        q.selected.clear();
        q.other.clear();
        for f in &mut q.fields {
            f.value.clear();
        }
    }
    // The daemon takes a card with a question left blank: what the user left
    // blank goes back as no answer, and the bot can ask again. Marking what
    // may stay empty (`--optional`) is for the card and the answer's words.
    card.state = ChoiceState::Answered;
}

/// What a typed field keeps of the value the UI sent: trimmed, and empty —
/// unanswered — when it is not a value of the field's kind. Plain text stays
/// as typed.
fn typed_answer(spec: &InputSpec, raw: &str) -> String {
    if spec.kind.is_text() {
        return raw.to_string();
    }
    let v = raw.trim();
    let fits = match spec.kind {
        FieldKind::Number | FieldKind::Slider => number(v).is_some_and(|n| {
            spec.min.as_deref().and_then(number).is_none_or(|min| n >= min)
                && spec.max.as_deref().and_then(number).is_none_or(|max| n <= max)
        }),
        FieldKind::Date => is_date(v),
        FieldKind::Time => is_answer_time(v),
        FieldKind::Datetime => is_answer_datetime(v),
        FieldKind::Daterange => date_range(v).is_some(),
        _ => true,
    };
    if fits {
        v.to_string()
    } else {
        String::new()
    }
}

/// A finite number, as `crew ask` and the card write one.
fn number(raw: &str) -> Option<f64> {
    raw.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

fn digits(raw: &str) -> Option<u32> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok()
}

/// `YYYY-MM-DD`, a day that exists.
fn is_date(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let (Some(y), Some(m), Some(d)) = (digits(&raw[..4]), digits(&raw[5..7]), digits(&raw[8..])) else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&d)
}

/// `HH:MM`, 24-hour.
fn is_time(raw: &str) -> bool {
    let b = raw.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && digits(&raw[..2]).is_some_and(|h| h < 24)
        && digits(&raw[3..]).is_some_and(|m| m < 60)
}

/// `YYYY-MM-DDTHH:MM`, the form `--min`, `--max` and `--default` take.
fn is_datetime(raw: &str) -> bool {
    raw.len() == 16 && raw.as_bytes()[10] == b'T' && is_date(&raw[..10]) && is_time(&raw[11..])
}

/// A time the card sent: `HH:MM`, or `HH:MM:SS`.
fn is_answer_time(raw: &str) -> bool {
    match raw.len() {
        5 => is_time(raw),
        8 => raw.as_bytes()[5] == b':' && is_time(&raw[..5]) && digits(&raw[6..]).is_some_and(|s| s < 60),
        _ => false,
    }
}

/// A date and time the card sent: `2026-12-01T22:00`, with seconds and a
/// `Z` or `+09:00` offset when it has them.
fn is_answer_datetime(raw: &str) -> bool {
    if !raw.is_char_boundary(10) || raw.as_bytes().get(10) != Some(&b'T') || !is_date(&raw[..10]) {
        return false;
    }
    let rest = &raw[11..];
    let (clock, offset) = match rest.find(['Z', 'z', '+', '-']) {
        Some(at) => rest.split_at(at),
        None => (rest, ""),
    };
    let clock = clock.split_once('.').map_or(clock, |(c, frac)| {
        if digits(frac).is_some() {
            c
        } else {
            ""
        }
    });
    let offset_ok = match offset {
        "" | "Z" | "z" => true,
        o => o.len() == 6 && is_time(&o[1..]),
    };
    is_answer_time(clock) && offset_ok
}

/// `YYYY-MM-DD/YYYY-MM-DD`, the start not after the end.
fn date_range(raw: &str) -> Option<(&str, &str)> {
    let (from, to) = raw.split_once('/')?;
    let (from, to) = (from.trim(), to.trim());
    (is_date(from) && is_date(to) && from <= to).then_some((from, to))
}

/// The options each kind takes, by their `crew ask` flag.
const KIND_OPTIONS: [(&str, &[FieldKind]); 12] = {
    use FieldKind::*;
    [
        ("--min", &[Date, Datetime, Daterange, Number, Slider]),
        ("--max", &[Date, Datetime, Daterange, Number, Slider]),
        ("--step", &[Time, Datetime, Number, Slider]),
        ("--unit", &[Number, Slider]),
        ("--default", &[Date, Time, Datetime, Daterange, Number, Slider]),
        ("--left", &[Slider]),
        ("--right", &[Slider]),
        ("--ticks", &[Slider]),
        ("--accept", &[File]),
        ("--many", &[File, Bot]),
        ("--groups", &[Bot]),
        ("--item", &[Order]),
    ]
};

/// The `crew ask` flags `spec` has set.
fn set_options(spec: &InputSpec) -> Vec<&'static str> {
    let set = [
        spec.min.is_some(),
        spec.max.is_some(),
        spec.step.is_some(),
        spec.unit.is_some(),
        spec.default_value.is_some(),
        spec.left.is_some(),
        spec.right.is_some(),
        spec.ticks,
        spec.accept.is_some(),
        spec.many,
        spec.groups,
        !spec.items.is_empty(),
    ];
    KIND_OPTIONS
        .iter()
        .zip(set)
        .filter(|(_, on)| *on)
        .map(|((flag, _), _)| *flag)
        .collect()
}

fn or_list(kinds: &[FieldKind]) -> String {
    let names: Vec<&str> = kinds.iter().map(|k| k.name()).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// Whether an input's options fit its kind and read as that kind's values.
/// The reason it does not names the `crew ask` flags.
pub fn check_input(spec: &InputSpec) -> Result<(), String> {
    let kind = spec.kind;
    for flag in set_options(spec) {
        let (_, fits) = KIND_OPTIONS.iter().find(|(f, _)| *f == flag).expect("listed");
        if !fits.contains(&kind) {
            return Err(format!(
                "{flag} does not fit --type {}; it goes on {}",
                kind.name(),
                or_list(fits)
            ));
        }
    }
    let (min, max, default) = (spec.min.as_deref(), spec.max.as_deref(), spec.default_value.as_deref());
    if spec.step.is_some_and(|s| !s.is_finite() || s <= 0.0) {
        return Err("--step has to be above 0".into());
    }
    match kind {
        FieldKind::Order => {
            if spec.items.iter().all(|i| i.trim().is_empty()) {
                return Err("--type order needs the things to put in order: an --item for each".into());
            }
        }
        FieldKind::Number | FieldKind::Slider => {
            if kind == FieldKind::Slider && (min.is_none() || max.is_none()) {
                return Err("--type slider needs --min and --max".into());
            }
            let read = |flag: &str, v: Option<&str>| match v {
                None => Ok(None),
                Some(v) => number(v).map(Some).ok_or(format!("{flag} {v} is not a number")),
            };
            let (lo, hi, at) = (read("--min", min)?, read("--max", max)?, read("--default", default)?);
            in_order(lo, hi, at)?;
        }
        FieldKind::Date | FieldKind::Datetime | FieldKind::Daterange => {
            let (form, ok): (&str, fn(&str) -> bool) = if kind == FieldKind::Datetime {
                ("YYYY-MM-DDTHH:MM", is_datetime)
            } else {
                ("YYYY-MM-DD", is_date)
            };
            for (flag, v) in [("--min", min), ("--max", max)] {
                if let Some(v) = v.filter(|v| !ok(v)) {
                    return Err(format!("{flag} {v} is not a {} as {form}", kind.name()));
                }
            }
            let ends: Vec<&str> = match default {
                None => Vec::new(),
                Some(v) if kind == FieldKind::Daterange => match date_range(v) {
                    Some((from, to)) => vec![from, to],
                    None => {
                        return Err(format!(
                            "--default {v} is not a range as YYYY-MM-DD/YYYY-MM-DD, the start first"
                        ))
                    }
                },
                Some(v) if ok(v) => vec![v],
                Some(v) => return Err(format!("--default {v} is not a {} as {form}", kind.name())),
            };
            // ISO dates sort as text.
            in_order(min, max, None)?;
            for at in ends {
                in_order(min, max, Some(at))?;
            }
        }
        FieldKind::Time => {
            if let Some(v) = default.filter(|v| !is_time(v)) {
                return Err(format!("--default {v} is not a time as HH:MM"));
            }
        }
        _ => {}
    }
    if matches!(kind, FieldKind::Time | FieldKind::Datetime) && spec.step.is_some_and(|s| s.fract() != 0.0) {
        return Err(format!("--step on a {} is whole minutes", kind.name()));
    }
    Ok(())
}

/// `min` below `max`, and `at` between them.
fn in_order<T: PartialOrd + std::fmt::Display>(min: Option<T>, max: Option<T>, at: Option<T>) -> Result<(), String> {
    if let (Some(lo), Some(hi)) = (&min, &max) {
        if lo >= hi {
            return Err(format!("--min {lo} has to be below --max {hi}"));
        }
    }
    if let Some(at) = at {
        if min.as_ref().is_some_and(|lo| at < *lo) || max.as_ref().is_some_and(|hi| at > *hi) {
            return Err(format!("--default {at} is outside --min and --max"));
        }
    }
    Ok(())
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
        closed_by_bot: None,
        title: None,
        about: None,
        delivery: None,
        held_until: None,
        hold_ms: None,
        answer_row: None,
        snoozed_until: None,
        resurfaced: false,
        handed_to: None,
        handed_note: None,
        answered_by: None,
        declined: None,
        crew_only: false,
        closed_by_user: false,
        close_row: None,
        account: None,
        routed: None,
        for_bot: None,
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
        optional: false,
        when: Vec::new(),
        question: question.to_string(),
        header,
        hint,
        options: out,
        fields,
        multi,
        selected: Vec::new(),
        other: String::new(),
        spawn_picks: Vec::new(),
        spawn_facts: None,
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
        spec: InputSpec::default(),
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
            fields: Vec::new(),
            recommended,
            exclusive: false,
            id: id.clone(),
            label: id,
            description: Some(s),
            spawn: None,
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
        fields: Vec::new(),
        recommended: on_label || on_desc,
        exclusive: false,
        id: letter_id(i),
        label,
        description,
        spawn: None,
    })
}

/// The badge a card shows, and the option id: A–Z, then 27, 28, … A later
/// row never wears A again, so a letter never picks the wrong option.
pub(crate) fn letter_id(i: usize) -> String {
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
                optional: false,
                when: Vec::new(),
                question: question.to_string(),
                header: None,
                hint: None,
                options: opts,
                fields: Vec::new(),
                multi: false,
                selected: Vec::new(),
                other: String::new(),
                spawn_picks: Vec::new(),
                spawn_facts: None,
            }],
            state: ChoiceState::Pending,
            closed_by_bot: None,
            title: None,
            about: None,
            delivery: None,
            held_until: None,
            hold_ms: None,
            answer_row: None,
            snoozed_until: None,
            resurfaced: false,
            handed_to: None,
            handed_note: None,
            answered_by: None,
            declined: None,
            crew_only: false,
            closed_by_user: false,
            close_row: None,
            account: None,
            routed: None,
            for_bot: None,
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
        fields: Vec::new(),
        recommended,
        exclusive: false,
        id: id.clone(),
        label: id,
        description,
        spawn: None,
    })
}

pub(crate) fn looks_like_ask(question: &str) -> bool {
    let q = question.trim();
    if q.is_empty() {
        return false;
    }
    let lower = q.to_ascii_lowercase();
    // "option" is not an ask by itself. "I gave the lead three options:" is a
    // report, and a card made from it stays open after the reply is done.
    [
        "which", "pick", "choose", "select", "고르", "어느", "어떤", "선택", "골라",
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

    /// An input beside options is extra unless marked required; on its own
    /// it is the answer. An older card with neither mark reads the same way.
    #[test]
    fn an_input_beside_options_may_stay_empty_unless_required() {
        let field = |optional: bool, required: bool| ChoiceField {
            id: "i1".into(),
            label: "새 Key ID".into(),
            value: String::new(),
            secret: false,
            spec: InputSpec { optional, required, ..InputSpec::default() },
        };
        let mut q = ChoiceQuestion {
            question: "키?".into(),
            options: vec![ChoiceOption { id: "a".into(), label: "그대로".into(), description: None, image: None, recommended: false, exclusive: false, fields: vec![], spawn: None }],
            ..serde_json::from_str::<ChoiceQuestion>(r#"{"question":"x"}"#).unwrap()
        };
        assert!(field_optional(&q, &field(false, false)));
        assert!(!field_optional(&q, &field(false, true)));
        q.options.clear();
        assert!(!field_optional(&q, &field(false, false)));
        assert!(field_optional(&q, &field(true, false)));
        // The old card, before `required`, from its JSON.
        let old: ChoiceField = serde_json::from_str(r#"{"id":"i1","label":"새 Key ID"}"#).unwrap();
        assert!(!old.spec.required);
    }

    use super::*;

    /// A one-question card with one field of `kind` holding `value`.
    fn typed_card(label: &str, spec: InputSpec, value: &str) -> ChoiceCard {
        let mut card = card_from_asks(&[AskQuestion {
            question: "Q".into(),
            inputs: vec![label.into()],
            input_specs: vec![spec],
            ..AskQuestion::default()
        }])
        .unwrap();
        card.questions[0].fields[0].value = value.into();
        card
    }

    fn kind(kind: FieldKind) -> InputSpec {
        let items = if kind == FieldKind::Order { vec!["A".into(), "B".into()] } else { Vec::new() };
        InputSpec { kind, items, ..InputSpec::default() }
    }

    #[test]
    fn a_field_is_built_from_its_spec() {
        let slider = InputSpec {
            kind: FieldKind::Slider,
            min: Some("0".into()),
            max: Some("10".into()),
            ..InputSpec::default()
        };
        let card = typed_card("만족도", slider.clone(), "");
        assert_eq!(card.questions[0].fields[0].spec, slider);
        // A password field is text; a date that says 비밀번호 is not masked.
        assert!(typed_card("비밀번호", InputSpec::default(), "").questions[0].fields[0].secret);
        assert!(!typed_card("비밀번호 바꾼 날", kind(FieldKind::Date), "").questions[0].fields[0].secret);
        // The daemon checks a spec too, for a request that skipped the CLI.
        let err = card_from_asks(&[AskQuestion {
            question: "Q".into(),
            inputs: vec!["순서".into()],
            input_specs: vec![InputSpec { kind: FieldKind::Order, ..InputSpec::default() }],
            ..AskQuestion::default()
        }])
        .unwrap_err();
        assert!(err.to_string().starts_with("ask input 순서: --type order needs"), "{err}");
        // A missing spec is text.
        let card = card_from_asks(&[AskQuestion {
            question: "Q".into(),
            inputs: vec!["a".into(), "b".into()],
            input_specs: vec![kind(FieldKind::Url)],
            ..AskQuestion::default()
        }])
        .unwrap();
        let kinds: Vec<FieldKind> = card.questions[0].fields.iter().map(|f| f.spec.kind).collect();
        assert_eq!(kinds, [FieldKind::Url, FieldKind::Text]);
    }

    #[test]
    fn each_kind_reads_back_to_the_bot() {
        let answer = |label: &str, k: FieldKind, value: &str| format_answer(&typed_card(label, kind(k), value));
        assert_eq!(answer("출발", FieldKind::Date, "2026-12-20"), "Q\n출발: 2026-12-20");
        assert_eq!(answer("시간", FieldKind::Time, "15:30"), "Q\n시간: 15:30");
        assert_eq!(answer("시작", FieldKind::Datetime, "2026-12-01T22:00:00+09:00"), "Q\n시작: 2026-12-01T22:00:00+09:00");
        assert_eq!(answer("기간", FieldKind::Daterange, "2026-12-24/2026-12-27"), "Q\n기간: 2026-12-24/2026-12-27");
        assert_eq!(answer("인원", FieldKind::Number, "4"), "Q\n인원: 4");
        assert_eq!(answer("사이트", FieldKind::Url, "https://x.example"), "Q\n사이트: https://x.example");
        assert_eq!(answer("메일", FieldKind::Email, "a@x.example"), "Q\n메일: a@x.example");
        assert_eq!(answer("폴더", FieldKind::Folder, "/Users/me/work"), "Q\n폴더: /Users/me/work");
        assert_eq!(
            answer("담당", FieldKind::Bot, "bot-x (이름), group:g1 (그룹)"),
            "Q\n담당: bot-x (이름), group:g1 (그룹)"
        );
        assert_eq!(answer("메모", FieldKind::Long, "한 줄"), "Q\n메모: 한 줄");
        assert_eq!(
            answer("메모", FieldKind::Long, "첫 줄\n\n  들여 쓴 줄\n"),
            "Q\n메모:\n  첫 줄\n\n    들여 쓴 줄"
        );
        assert_eq!(answer("메모", FieldKind::Text, "a\nb"), "Q\n메모:\n  a\n  b");
        assert_eq!(answer("순서", FieldKind::Order, "B\nA\n\nC"), "Q\n순서:\n  1. B\n  2. A\n  3. C");
        assert_eq!(answer("자료", FieldKind::File, "/tmp/a.pdf"), "Q\n자료: attached: /tmp/a.pdf");
        assert_eq!(
            answer("자료", FieldKind::File, "/tmp/a.pdf\n/tmp/b 2.png"),
            "Q\n자료:\n  attached: /tmp/a.pdf\n  attached: /tmp/b 2.png"
        );
        assert_eq!(answer("출발", FieldKind::Date, "  "), "Q → (답 없음)");
        // A secret is masked whole, however many lines it has.
        let mut card = typed_card("비밀번호", InputSpec::default(), "abc\ndef");
        assert_eq!(format_answer_masked(&card), "Q\n비밀번호: ••••••");
        card.questions[0].fields[0].value = "abc".into();
        assert_eq!(format_answer(&card), "Q\n비밀번호: abc");
    }

    #[test]
    fn a_typed_answer_that_does_not_fit_is_no_answer() {
        let kept = |spec: InputSpec, raw: &str| {
            let mut card = typed_card("칸", spec, "");
            apply_answers(&mut card, &[], &[vec![raw.to_string()]], &[], false);
            card.questions[0].fields[0].value.clone()
        };
        let number = |min: &str, max: &str| InputSpec {
            kind: FieldKind::Number,
            min: Some(min.into()).filter(|s: &String| !s.is_empty()),
            max: Some(max.into()).filter(|s: &String| !s.is_empty()),
            ..InputSpec::default()
        };
        assert_eq!(kept(number("1", "10"), " 4 "), "4");
        assert_eq!(kept(number("1", "10"), "2.5"), "2.5");
        assert_eq!(kept(number("1", "10"), "11"), "");
        assert_eq!(kept(number("1", "10"), "0"), "");
        assert_eq!(kept(number("", ""), "-3"), "-3");
        assert_eq!(kept(number("", ""), "네 명"), "");
        assert_eq!(kept(number("", ""), "NaN"), "");
        let slider = InputSpec { kind: FieldKind::Slider, ..number("0", "5") };
        assert_eq!(kept(slider.clone(), "5"), "5");
        assert_eq!(kept(slider, "6"), "");

        assert_eq!(kept(kind(FieldKind::Date), "2026-12-20 "), "2026-12-20");
        assert_eq!(kept(kind(FieldKind::Date), "2026-02-29"), "");
        assert_eq!(kept(kind(FieldKind::Date), "2028-02-29"), "2028-02-29");
        assert_eq!(kept(kind(FieldKind::Date), "12/20"), "");
        assert_eq!(kept(kind(FieldKind::Time), "15:30"), "15:30");
        assert_eq!(kept(kind(FieldKind::Time), "15:30:00"), "15:30:00");
        assert_eq!(kept(kind(FieldKind::Time), "24:00"), "");
        assert_eq!(kept(kind(FieldKind::Time), "오후 3시"), "");
        for ok in ["2026-12-01T22:00:00+09:00", "2026-12-01T22:00", "2026-12-01T22:00:00Z", "2026-12-01T22:00:00.000-05:00"] {
            assert_eq!(kept(kind(FieldKind::Datetime), ok), ok);
        }
        for bad in ["2026-12-01", "2026-12-01 22:00", "2026-12-01T22", "2026-12-01T22:00+9", "2026-12-01T22:00:00+09:00x"] {
            assert_eq!(kept(kind(FieldKind::Datetime), bad), "", "{bad}");
        }
        assert_eq!(kept(kind(FieldKind::Daterange), "2026-12-24/2026-12-27"), "2026-12-24/2026-12-27");
        assert_eq!(kept(kind(FieldKind::Daterange), "2026-12-24/2026-12-24"), "2026-12-24/2026-12-24");
        assert_eq!(kept(kind(FieldKind::Daterange), "2026-12-27/2026-12-24"), "");
        assert_eq!(kept(kind(FieldKind::Daterange), "2026-12-24"), "");
        // Other kinds are only trimmed; plain text stays as typed.
        assert_eq!(kept(kind(FieldKind::Url), " https://x.example "), "https://x.example");
        assert_eq!(kept(kind(FieldKind::Order), "B\nA\n"), "B\nA");
        assert_eq!(kept(InputSpec::default(), " 그대로 "), " 그대로 ");
    }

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

    /// A status report that lists options for someone else is not a question
    /// to the user. Reading it as one left the bot asking after the reply ended.
    #[test]
    fn a_report_that_mentions_options_is_not_a_picker() {
        let text = "Done.\n\nI gave the lead three options:\n1. I fix the test myself.\n2. Wait for the Windows port.\n3. Re-run CI once more.\n";
        let (rest, card) = split_from_text(text);
        assert!(card.is_none(), "{rest}");
        assert!(rest.contains("I gave the lead three options:"));
        let (_, card) = split_from_text("Which option?\n1. red\n2. blue\n");
        assert!(card.is_some());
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
        assert_eq!(format_answer(&card), "어느 쪽을 고를래? → (답 없음)");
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
        assert_eq!(format_answer(&card), "어느 쪽? → (답 없음)");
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
            "머지해도 될까요? → 네\n어느 스키마? → (답 없음)\n브랜치 이름 → (답 없음)"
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
        assert_eq!(format_answer(&card), "이름 → (답 없음)");

        let mut card =
            from_tool_detail(r#"{"question":"이름","inputs":[{"label":"이름"}]}"#).unwrap();
        apply_answers(&mut card, &[], &[vec!["Ada".into()]], &[], false);
        assert_eq!(format_answer(&card), "이름\n이름: Ada");
    }

    #[test]
    fn a_required_input_left_empty_beside_another_says_no_answer() {
        let mut card = card_from_asks(&[AskQuestion {
            question: "배포".into(),
            inputs: vec!["브랜치".into(), "메모".into()],
            input_specs: vec![
                InputSpec::default(),
                InputSpec {
                    optional: true,
                    ..InputSpec::default()
                },
            ],
            ..AskQuestion::default()
        }])
        .unwrap();
        apply_answers(&mut card, &[], &[vec![" ".into(), "나중에".into()]], &[], false);
        assert_eq!(format_answer(&card), "배포\n브랜치: (답 없음)\n메모: 나중에");
    }

    #[test]
    fn what_may_stay_empty_reads_as_left_empty() {
        let mut card = card_from_asks(&[
            AskQuestion {
                question: "연락처".into(),
                inputs: vec!["이메일".into(), "메모".into()],
                input_specs: vec![InputSpec::default(), InputSpec { optional: true, ..InputSpec::default() }],
                ..AskQuestion::default()
            },
            AskQuestion {
                question: "더 할 말?".into(),
                options: vec!["A".into(), "B".into()],
                optional: true,
                ..AskQuestion::default()
            },
            AskQuestion {
                question: "꼭 답할 것".into(),
                options: vec!["A".into(), "B".into()],
                ..AskQuestion::default()
            },
            AskQuestion {
                question: "덧붙일 것".into(),
                inputs: vec!["메모".into()],
                input_specs: vec![InputSpec { optional: true, ..InputSpec::default() }],
                ..AskQuestion::default()
            },
        ])
        .unwrap();
        assert!(card.questions[0].fields[1].spec.optional);
        assert!(!card.questions[0].optional && card.questions[1].optional);
        let line = serde_json::to_string(&card.questions[0]).unwrap();
        assert_eq!(line.matches("optional").count(), 1, "{line}");
        apply_answers(&mut card, &[], &[vec!["a@b.c".into(), " ".into()]], &[], false);
        assert_eq!(
            format_answer(&card),
            "연락처\n이메일: a@b.c\n메모: (비움)\n더 할 말? → (비움)\n꼭 답할 것 → (답 없음)\n덧붙일 것 → (비움)"
        );
    }

    #[test]
    fn option_fields_go_on_their_options_and_the_answer_stays_the_label() {
        let field = |option: usize, key: &str, value: &str| crate::protocol::AskOptionField {
            option,
            key: key.into(),
            value: value.into(),
        };
        let ask = AskQuestion {
            question: "어떻게 보일까요?".into(),
            options: vec!["배지만: 숫자 옆 배지".into(), "배너".into()],
            option_fields: vec![field(0, " 비용 ", " 반나절 "), field(1, "비용", "하루")],
            ..AskQuestion::default()
        };
        let mut card = card_from_asks(std::slice::from_ref(&ask)).unwrap();
        let rows = |o: usize| card.questions[0].options[o].fields.clone();
        assert_eq!(rows(0), vec![OptionField { key: "비용".into(), value: "반나절".into() }]);
        assert_eq!(rows(1)[0].value, "하루");
        apply_answers(&mut card, &[vec!["A".into()]], &[], &[], false);
        assert_eq!(format_answer(&card), "어떻게 보일까요? → 배지만 — 숫자 옆 배지", "no rows in the answer");

        // A request that skipped the CLI is checked too.
        let off = AskQuestion { option_fields: vec![field(2, "비용", "x")], ..ask.clone() };
        assert!(card_from_asks(&[off]).is_err());
        let blank = AskQuestion { option_fields: vec![field(0, "비용", " ")], ..ask.clone() };
        assert!(card_from_asks(&[blank]).is_err());
        let twice = AskQuestion { option_fields: vec![field(0, "비용", "1"), field(0, "비용", "2")], ..ask };
        assert!(card_from_asks(&[twice]).is_err());
    }

    /// Q1 네/아니요; Q2 only after 네; Q3 only after Q2's B or C; Q4 always.
    fn chained_card() -> ChoiceCard {
        let when = |q: usize, any: &[&str]| crate::protocol::Condition { q, any: any.iter().map(|s| s.to_string()).collect() };
        let ask = |q: &str, options: &[&str], when: Vec<crate::protocol::Condition>| AskQuestion {
            question: q.into(),
            options: options.iter().map(|s| s.to_string()).collect(),
            when,
            ..AskQuestion::default()
        };
        card_from_asks(&[
            ask("바꿀까요?", &["네", "아니요"], vec![]),
            ask("어느 쪽으로?", &["A", "B: 배너", "C (추천)"], vec![when(0, &["네"])]),
            ask("배너 문구는?", &["짧게", "길게"], vec![when(1, &["B", "C"])]),
            ask("언제?", &["오늘", "내일"], vec![]),
        ])
        .unwrap()
    }

    fn pick(card: &ChoiceCard, answers: &[&str]) -> ChoiceCard {
        let mut card = card.clone();
        let answers: Vec<Vec<String>> = answers
            .iter()
            .map(|a| a.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect())
            .collect();
        apply_answers(&mut card, &answers, &[], &[], false);
        card
    }

    #[test]
    fn a_follow_up_is_on_the_path_only_when_every_earlier_answer_fits() {
        let card = chained_card();
        assert_eq!(card.questions[2].when[0].any, vec!["B", "C"], "labels as the card shows them");
        assert_eq!(shown_questions(&card.questions), vec![true, false, false, true], "nothing picked yet");
        let on = |answers: &[&str]| shown_questions(&pick(&card, answers).questions);
        assert_eq!(on(&["A", "B", "A", "A"]), vec![true, true, true, true]);
        assert_eq!(on(&["A", "A", "A", "A"]), vec![true, true, false, true], "Q2's A does not lead to Q3");
        // Q3 hangs on Q2, which hangs on Q1: 아니요 takes both off the path,
        // even with a stray pick left on Q2.
        assert_eq!(on(&["B", "B", "A", "A"]), vec![true, false, false, true]);

        let mut both = chained_card();
        both.questions[2].when.push(crate::protocol::Condition { q: 0, any: vec!["아니요".into()] });
        assert_eq!(shown_questions(&pick(&both, &["A", "B"]).questions)[2], false, "every --if has to hold");
    }

    #[test]
    fn an_answer_off_the_path_is_dropped_and_not_read_back() {
        let card = pick(&chained_card(), &["B", "B", "A", "B"]);
        assert!(card.questions[1].selected.is_empty() && card.questions[2].selected.is_empty());
        assert_eq!(format_answer(&card), "바꿀까요? → 아니요\n언제? → 내일");
        let card = pick(&chained_card(), &["A", "C", "", "A"]);
        assert_eq!(
            format_answer(&card),
            "바꿀까요? → 네\n어느 쪽으로? → C\n배너 문구는? → (답 없음)\n언제? → 오늘"
        );
    }

    #[test]
    fn a_condition_names_an_earlier_question_and_one_of_its_options() {
        let ask = |when: crate::protocol::Condition| {
            let mut asks = vec![
                AskQuestion { question: "Q1".into(), options: vec!["A".into(), "B".into()], ..AskQuestion::default() },
                AskQuestion { question: "Q2".into(), inputs: vec!["메모".into()], ..AskQuestion::default() },
                AskQuestion { question: "Q3".into(), options: vec!["x".into(), "y".into()], ..AskQuestion::default() },
            ];
            asks[2].when.push(when);
            card_from_asks(&asks)
        };
        let when = |q: usize, any: &[&str]| crate::protocol::Condition { q, any: any.iter().map(|s| s.to_string()).collect() };
        assert!(ask(when(0, &["A"])).is_ok());
        assert!(ask(when(2, &["x"])).is_err(), "itself");
        assert!(ask(when(1, &["메모"])).is_err(), "no options");
        assert!(ask(when(0, &["C"])).is_err(), "not an option");
        assert!(ask(when(0, &[])).is_err(), "no option named");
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
