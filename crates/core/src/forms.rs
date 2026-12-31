//! Reads and fills the fields of a PDF form. The changes go at the end of the file, so each part that nobody changed stays
//! byte for byte as it was. Crewdy keeps a copy of each form that the person said yes to, in a folder that no bot can write,
//! and says so on a card when a bot wants to use a form with that name that is not the same file.

use crate::api::Crewdy;
use crate::approvals::Ask;
use crate::turns::{FILES, Job};
use crate::redact::{is_hidden, visible_line};
use crate::{Result, attached, bot_dir, data_dir, files, hash, pdf};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, decode_text_string, dictionary, text_string};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const READ_ONLY: i64 = 1;
const REQUIRED: i64 = 1 << 1;
const MANY_LINES: i64 = 1 << 12;
const PASSWORD: i64 = 1 << 13;
const RADIO: i64 = 1 << 15;
const PUSH_BUTTON: i64 = 1 << 16;
const OWN_TEXT: i64 = 1 << 18;
const CELLS: i64 = 1 << 24;

/// The folder of a bot with the forms that the person said yes to, each in a folder with the hash of the file as its name.
const FORMS: &str = "forms";
/// The filled forms that wait for the yes, in the same way.
const WAITING: &str = "waiting";
const SIZE_LIMIT: u64 = 50 * 1024 * 1024;

const FIELD_LIMIT: usize = 2_000;
const DEPTH_LIMIT: usize = 20;
/// The most letters of one text of the form that a bot or a card gets.
const TEXT_LIMIT: usize = 500;
const OPTION_LIMIT: usize = 300;
const NEW_LIMIT: usize = 5_000;
/// The most that the list of the fields can have. A bot reads it in one piece.
const LIST_LIMIT: usize = 200_000;
/// The text of a form that sets no size of its own.
const SIZE: f32 = 12.0;
/// Smaller text is hard to read on paper.
const SMALLEST: f32 = 6.0;
const EDGE: f32 = 2.0;
const LINE: f32 = 1.15;

/// How wide the letters of Helvetica are, from the space to the tilde, in thousandths of the size.
const WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278,
    584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944,
    667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500,
    278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
/// The letters that a PDF with Western text has in the bytes 0x80 to 0x9F.
const EXTRA: [(char, u8); 12] = [
    ('€', 0x80), ('‚', 0x82), ('„', 0x84), ('…', 0x85), ('‘', 0x91), ('’', 0x92), ('“', 0x93), ('”', 0x94), ('•', 0x95), ('–', 0x96), ('—', 0x97),
    ('™', 0x99),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Text,
    /// A box with a mark or none.
    Check,
    /// One of several round buttons.
    Buttons,
    List,
}

/// What a field takes from the ones above it.
#[derive(Clone, Default)]
struct Above {
    name: String,
    kind: Vec<u8>,
    flags: i64,
    value: Option<Object>,
    look: Vec<u8>,
    limit: Option<i64>,
}

struct Field {
    id: ObjectId,
    name: String,
    /// What the form says about the field to a person, or empty.
    label: String,
    kind: Kind,
    flags: i64,
    value: String,
    /// The value in the file, and the text that a person sees.
    options: Vec<(String, String)>,
    limit: Option<usize>,
    /// The places on the pages where the field shows.
    places: Vec<ObjectId>,
    look: Vec<u8>,
}

/// One value that a fill changes, for the person to check.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub name: String,
    pub old: String,
    pub new: String,
}

/// A filled form, what is different in it, and whether it has scripts that can change a value later.
pub struct Filled {
    pub bytes: Vec<u8>,
    pub changes: Vec<Change>,
    pub scripts: bool,
}

struct Form {
    fields: Vec<Field>,
    scripts: bool,
    pages: BTreeMap<ObjectId, u32>,
}

fn number(object: &Object) -> Option<f32> {
    object.as_float().ok()
}

fn words(object: &Object) -> String {
    match object {
        Object::Name(name) => String::from_utf8_lossy(name).into_owned(),
        Object::Array(all) => all.iter().map(words).collect::<Vec<_>>().join(", "),
        other => decode_text_string(other).unwrap_or_default(),
    }
}

fn list<'a>(document: &'a Document, dict: &'a Dictionary, key: &[u8]) -> &'a [Object] {
    dict.get_deref(key, document).and_then(Object::as_array).map_or(&[], Vec::as_slice)
}

/// The names of the pictures that a button has when it is on.
fn on_states(document: &Document, place: ObjectId) -> Vec<String> {
    let states = document.get_dictionary(place).and_then(|place| document.get_dict_in_dict(place, b"AP")).and_then(|looks| document.get_dict_in_dict(looks, b"N"));
    let names = states.map(|states| states.iter().map(|(name, _)| String::from_utf8_lossy(name).into_owned()).collect::<Vec<_>>());
    names.unwrap_or_default().into_iter().filter(|name| name != "Off").collect()
}

impl Field {
    fn has(&self, flag: i64) -> bool {
        self.flags & flag != 0
    }

    fn new(document: &Document, id: ObjectId, above: Above, dict: &Dictionary, places: Vec<ObjectId>) -> Option<Self> {
        let raw = above.value.as_ref().and_then(|value| document.dereference(value).ok()).map(|(_, value)| words(value)).unwrap_or_default();
        let choices: Vec<(String, String)> = list(document, dict, b"Opt")
            .iter()
            .filter_map(|option| document.dereference(option).ok())
            .map(|(_, option)| match option.as_array() {
                Ok(pair) => (pair.first().map(words).unwrap_or_default(), pair.last().map(words).unwrap_or_default()),
                Err(_) => (words(option), words(option)),
            })
            .collect();
        let (kind, options) = match above.kind.as_slice() {
            b"Tx" => (Kind::Text, vec![]),
            b"Ch" => (Kind::List, choices),
            b"Btn" if above.flags & PUSH_BUTTON == 0 => {
                let mut states: Vec<(String, String)> = Vec::new();
                for (at, place) in places.iter().enumerate() {
                    for state in on_states(document, *place) {
                        // With a list of texts, the names of the pictures are only numbers.
                        let shown = choices.get(at).map_or_else(|| state.clone(), |(_, shown)| shown.clone());
                        if !states.iter().any(|(known, _)| *known == state) {
                            states.push((state, shown));
                        }
                    }
                }
                let one = states.len() == 1 && above.flags & RADIO == 0;
                (if one { Kind::Check } else { Kind::Buttons }, states)
            }
            _ => return None,
        };
        let shown = options.iter().find(|(own, _)| *own == raw).map(|(_, shown)| shown.clone());
        let value = match kind {
            Kind::Check => if shown.is_some() { "yes" } else { "no" }.into(),
            Kind::Buttons => shown.unwrap_or_default(),
            Kind::Text if above.flags & PASSWORD != 0 => String::new(),
            Kind::Text | Kind::List => shown.unwrap_or(raw),
        };
        let label = dict.get_deref(b"TU", document).map(words).unwrap_or_default();
        let limit = above.limit.and_then(|limit| usize::try_from(limit).ok()).filter(|limit| *limit > 0);
        Some(Self { id, name: above.name, label, kind, flags: above.flags, value, options, limit, places, look: above.look })
    }

    /// The value in the file for what the bot wants to put in, or why it cannot go in.
    fn takes(&self, value: &Value) -> std::result::Result<String, String> {
        let text = match value {
            Value::String(text) => text.trim().replace("\r\n", "\n").replace('\r', "\n"),
            Value::Bool(yes) => if *yes { "yes" } else { "no" }.into(),
            Value::Number(number) => number.to_string(),
            Value::Null => String::new(),
            _ => return Err(format!("“{}” takes one text", self.name)),
        };
        if self.has(READ_ONLY) {
            return Err(format!("“{}” is closed. The form does not let anyone change it", self.name));
        }
        if self.has(PASSWORD) {
            return Err(format!("“{}” is a password. Only the person can put it in", self.name));
        }
        if text.contains(is_hidden) {
            return Err(format!("The text for “{}” has a character that no one can see", self.name));
        }
        if text.chars().count() > NEW_LIMIT {
            return Err(format!("“{}” takes {NEW_LIMIT} letters at most", self.name));
        }
        let option = self.options.iter().find(|(own, shown)| own.eq_ignore_ascii_case(&text) || shown.eq_ignore_ascii_case(&text));
        match self.kind {
            Kind::Check => match text.to_lowercase().as_str() {
                "yes" | "true" => Ok(self.options[0].0.clone()),
                "no" | "false" | "" => Ok("Off".into()),
                _ => Err(format!("“{}” takes yes or no", self.name)),
            },
            Kind::Buttons if text.is_empty() => Ok("Off".into()),
            Kind::List if text.is_empty() || (option.is_none() && self.has(OWN_TEXT)) => Ok(text),
            Kind::Buttons | Kind::List => option.map(|(own, _)| own.clone()).ok_or_else(|| format!("“{}” takes one of its options. pdf_fields lists them", self.name)),
            Kind::Text if text.contains('\n') && !self.has(MANY_LINES) => Err(format!("“{}” takes one line", self.name)),
            Kind::Text => match self.limit.filter(|limit| text.chars().count() > *limit) {
                Some(limit) => Err(format!("“{}” takes {limit} letters at most", self.name)),
                None => Ok(text),
            },
        }
    }

    /// The text that a person sees for a value in the file.
    fn shown(&self, own: &str) -> String {
        match self.kind {
            Kind::Check => if own == "Off" { "no" } else { "yes" }.into(),
            Kind::Buttons if own == "Off" => String::new(),
            _ => self.options.iter().find(|(known, _)| known == own).map_or_else(|| own.into(), |(_, shown)| shown.clone()),
        }
    }
}

fn form(document: &Document) -> std::result::Result<Form, &'static str> {
    const NONE: &str = "This PDF has no fields to fill in";
    let top = document.catalog().and_then(|catalog| document.get_dict_in_dict(catalog, b"AcroForm")).map_err(|_| NONE)?;
    let look = top.get_deref(b"DA", document).and_then(Object::as_str).unwrap_or_default().to_vec();
    let (mut fields, mut signed, mut seen) = (Vec::new(), false, HashSet::new());
    let mut scripts = !list(document, top, b"CO").is_empty();
    let roots = list(document, top, b"Fields").iter().filter_map(|field| field.as_reference().ok());
    let mut open: Vec<(ObjectId, Above, usize)> = roots.map(|id| (id, Above { look: look.clone(), ..Above::default() }, 0)).collect();
    open.reverse();
    while let Some((id, mut above, depth)) = open.pop() {
        let Ok(dict) = document.get_dictionary(id) else { continue };
        if !seen.insert(id) || depth > DEPTH_LIMIT {
            continue;
        }
        if seen.len() > FIELD_LIMIT {
            return Err("This form has too many fields");
        }
        if let Ok(name) = dict.get_deref(b"T", document).map(words) {
            above.name = if above.name.is_empty() { name } else { format!("{}.{name}", above.name) };
        }
        if let Ok(kind) = dict.get_deref(b"FT", document).and_then(Object::as_name) {
            above.kind = kind.to_vec();
        }
        if let Ok(flags) = dict.get_deref(b"Ff", document).and_then(Object::as_i64) {
            above.flags = flags;
        }
        if let Ok(look) = dict.get_deref(b"DA", document).and_then(Object::as_str) {
            above.look = look.to_vec();
        }
        if let Ok(limit) = dict.get_deref(b"MaxLen", document).and_then(Object::as_i64) {
            above.limit = Some(limit);
        }
        if let Ok(value) = dict.get(b"V") {
            above.value = Some(value.clone());
        }
        scripts |= dict.has(b"AA");
        let kids: Vec<ObjectId> = list(document, dict, b"Kids").iter().filter_map(|kid| kid.as_reference().ok()).collect();
        let is_field = |kid: &ObjectId| document.get_dictionary(*kid).is_ok_and(|kid| kid.has(b"T"));
        if kids.iter().any(is_field) {
            open.extend(kids.into_iter().rev().map(|kid| (kid, above.clone(), depth + 1)));
            continue;
        }
        signed |= above.kind == b"Sig" && above.value.is_some();
        fields.extend(Field::new(document, id, above, dict, if kids.is_empty() { vec![id] } else { kids }));
    }
    if signed {
        return Err("Someone signed this PDF. A change would break the signature");
    }
    if fields.is_empty() {
        // The form is in a second format, which only Adobe Reader knows.
        return Err(if top.has(b"XFA") { "Only Adobe Reader can fill in this kind of form" } else { NONE });
    }
    Ok(Form { fields, scripts, pages: document.get_pages().into_iter().map(|(number, id)| (id, number)).collect() })
}

const UNREADABLE: &str = "Crewdy cannot read this PDF. It is broken, or it needs a password";

/// The fields of a form, as a bot reads them.
pub fn fields(bytes: &[u8]) -> Result<Value> {
    let read = |document: Document| {
        let Form { fields, pages, .. } = form(&document)?;
        let short = |text: &str| text.chars().take(TEXT_LIMIT).collect::<String>();
        let page_of = |field: &Field| {
            let place = document.get_dictionary(*field.places.first()?).ok()?;
            pages.get(&place.get(b"P").ok()?.as_reference().ok()?).copied()
        };
        Ok(Value::from_iter(fields.iter().map(|field| {
            let kind = match field.kind {
                Kind::Text if field.has(MANY_LINES) => "text with lines",
                Kind::Text => "text",
                Kind::Check => "yes or no",
                Kind::Buttons | Kind::List => "one of the options",
            };
            let mut out = json!({ "name": field.name, "kind": kind, "value": short(&field.value) });
            let mut add = |key: &str, value: Value| out[key] = value;
            if !field.label.is_empty() && field.label != field.name {
                add("label", json!(short(&field.label)));
            }
            if matches!(field.kind, Kind::Buttons | Kind::List) {
                add("options", field.options.iter().take(OPTION_LIMIT).map(|(_, shown)| short(shown)).collect());
            }
            if let Some(limit) = field.limit {
                add("most_letters", json!(limit));
            }
            if let Some(page) = page_of(field) {
                add("page", json!(page));
            }
            for (flag, key) in [(REQUIRED, "required"), (READ_ONLY, "closed")] {
                if field.has(flag) {
                    add(key, json!(true));
                }
            }
            out
        })))
    };
    let found: std::result::Result<Value, &'static str> = pdf::guarded(bytes, read).ok_or(UNREADABLE)?;
    Ok(found?)
}

fn western(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .map(|letter| match u32::from(letter) {
            code @ (0x20..=0x7E | 0xA0..=0xFF) => u8::try_from(code).ok(),
            _ => EXTRA.iter().find(|(known, _)| *known == letter).map(|(_, byte)| *byte),
        })
        .collect()
}

/// How wide a text is at the size 1.
fn width(text: &[u8]) -> f32 {
    let one = |byte: &u8| byte.checked_sub(b' ').and_then(|at| WIDTHS.get(usize::from(at))).copied().unwrap_or(600);
    text.iter().map(|byte| f32::from(one(byte))).sum::<f32>() / 1000.0
}

/// The lines of a text that fit in a box, or none when a word or the whole text is too large for it.
fn wrapped(text: &str, size: f32, wide: f32, high: f32) -> Option<Vec<Vec<u8>>> {
    let mut lines = Vec::new();
    for part in text.lines() {
        let mut line: Vec<u8> = Vec::new();
        for word in part.split(' ') {
            let word = western(word)?;
            let longer = if line.is_empty() { word.clone() } else { [line.as_slice(), b" ", &word].concat() };
            if width(&longer) * size <= wide {
                line = longer;
            } else {
                if width(&word) * size > wide {
                    return None;
                }
                lines.push(std::mem::replace(&mut line, word));
            }
        }
        lines.push(line);
    }
    #[allow(clippy::cast_precision_loss)]
    let needs = lines.len() as f32 * size * LINE;
    (needs <= high).then_some(lines)
}

/// The size and the color in a look such as "/Helv 10 Tf 0 0 1 rg". The size 0 means that the program chooses.
fn size_and_color(look: &[u8]) -> (f32, Vec<Operation>) {
    let operations = Content::decode(look).map(|content| content.operations).unwrap_or_default();
    let size = operations.iter().find(|one| one.operator == "Tf").and_then(|one| number(one.operands.get(1)?)).unwrap_or_default();
    (size.abs(), operations.into_iter().filter(|one| ["g", "rg", "k"].contains(&one.operator.as_str())).collect())
}

/// Fills a box or draws its line with the color that the form has for it.
fn painted(document: &Document, place: &Dictionary, key: &[u8], operators: [&str; 3]) -> Option<Operation> {
    let looks = document.get_dict_in_dict(place, b"MK").ok()?;
    let color = list(document, looks, key);
    let operator = match color.len() {
        1 => operators[0],
        3 => operators[1],
        4 => operators[2],
        _ => return None,
    };
    Some(Operation::new(operator, color.to_vec()))
}

/// The picture of a text in its box. None when the letters are not Western, because then only the program that shows the PDF has
/// a font for them.
fn drawn(document: &Document, field: &Field, place: &Dictionary, text: &str) -> std::result::Result<Option<Stream>, String> {
    let rect: Vec<f32> = list(document, place, b"Rect").iter().filter_map(number).collect();
    let [left, bottom, right, top] = rect[..] else { return Ok(None) };
    let (wide, high) = ((right - left).abs(), (top - bottom).abs());
    let turned = document.get_dict_in_dict(place, b"MK").and_then(|looks| looks.get(b"R")).and_then(Object::as_i64).is_ok_and(|turn| turn != 0);
    if turned || text.lines().any(|line| western(line).is_none()) {
        return Ok(None);
    }
    let look = place.get_deref(b"DA", document).and_then(Object::as_str).unwrap_or(&field.look);
    let (wanted, color) = size_and_color(look);
    let lines_of = |size: f32| -> Option<Vec<Vec<u8>>> {
        let inner = wide - 2.0 * EDGE;
        if field.has(MANY_LINES) {
            return wrapped(text, size, inner, high - 2.0 * EDGE);
        }
        let line = western(text)?;
        ((field.has(CELLS) && field.limit.is_some()) || width(&line) * size <= inner).then(|| vec![line])
    };
    let mut size = if wanted > 0.0 { wanted } else if field.has(MANY_LINES) { SIZE } else { SIZE.min((high - 2.0) * 0.8) };
    let lines = loop {
        if let Some(lines) = lines_of(size) {
            break lines;
        }
        size -= 0.5;
        if size < SMALLEST {
            return Err(format!("The text for “{}” is too long for its box", field.name));
        }
    };
    let real = |value: f32| Object::Real(value.into());
    let mut operations = vec![Operation::new("BMC", vec!["Tx".into()]), Operation::new("q", vec![])];
    let frame = |inset: f32| Operation::new("re", vec![real(inset), real(inset), real(wide - 2.0 * inset), real(high - 2.0 * inset)]);
    if let Some(paint) = painted(document, place, b"BG", ["g", "rg", "k"]) {
        operations.extend([paint, frame(0.0), Operation::new("f", vec![])]);
    }
    if let Some(paint) = painted(document, place, b"BC", ["G", "RG", "K"]) {
        operations.extend([paint, frame(0.5), Operation::new("S", vec![])]);
    }
    operations.extend([frame(1.0), Operation::new("W", vec![]), Operation::new("n", vec![]), Operation::new("BT", vec![])]);
    operations.extend(if color.is_empty() { vec![Operation::new("g", vec![0.into()])] } else { color });
    operations.push(Operation::new("Tf", vec!["F".into(), real(size)]));
    let align = place.get(b"Q").or_else(|_| document.get_dictionary(field.id).and_then(|dict| dict.get(b"Q"))).and_then(Object::as_i64).unwrap_or_default();
    let middle = high / 2.0 - size * 0.35;
    let mut put = |x: f32, y: f32, letters: &[u8]| {
        operations.push(Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), real(x), real(y)]));
        operations.push(Operation::new("Tj", vec![Object::string_literal(letters)]));
    };
    #[allow(clippy::cast_precision_loss)]
    if let Some(cells) = field.limit.filter(|_| field.has(CELLS)) {
        let cell = wide / cells as f32;
        for (at, letter) in lines.concat().chunks(1).enumerate() {
            put(cell * at as f32 + (cell - width(letter) * size) / 2.0, middle, letter);
        }
    } else {
        let first = if field.has(MANY_LINES) { high - EDGE - size } else { middle };
        for (at, line) in lines.iter().enumerate() {
            let free = wide - 2.0 * EDGE - width(line) * size;
            let x = EDGE + match align { 1 => free / 2.0, 2 => free, _ => 0.0 };
            put(x, first - at as f32 * size * LINE, line);
        }
    }
    operations.extend([Operation::new("ET", vec![]), Operation::new("Q", vec![]), Operation::new("EMC", vec![])]);
    let font = dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" };
    let looks = dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), real(wide), real(high)],
        "Resources" => dictionary! { "Font" => dictionary! { "F" => font } },
    };
    let content = Content { operations }.encode().map_err(|error| error.to_string())?;
    Ok(Some(Stream::new(looks, content)))
}

/// Puts one value in the new part of the file.
fn put(file: &mut IncrementalDocument, field: &Field, own: &str) -> std::result::Result<(), String> {
    let broken = |error: lopdf::Error| format!("Crewdy cannot change “{}”. {error}", field.name);
    file.opt_clone_object_to_new_document(field.id).map_err(broken)?;
    for place in &field.places {
        file.opt_clone_object_to_new_document(*place).map_err(broken)?;
    }
    let button = matches!(field.kind, Kind::Check | Kind::Buttons);
    let value = if button { Object::Name(own.into()) } else { text_string(own) };
    let dict = file.new_document.get_dictionary_mut(field.id).map_err(broken)?;
    dict.set("V", value);
    // These are second copies of the old value.
    dict.remove(b"RV");
    dict.remove(b"I");
    for place in &field.places {
        if button {
            let state = if on_states(file.get_prev_documents(), *place).iter().any(|state| state == own) { own } else { "Off" };
            file.new_document.get_dictionary_mut(*place).map_err(broken)?.set("AS", Object::Name(state.into()));
            continue;
        }
        let old = file.get_prev_documents();
        let picture = drawn(old, field, old.get_dictionary(*place).map_err(broken)?, &field.shown(own))?;
        let picture = picture.map(|picture| file.new_document.add_object(picture));
        let place = file.new_document.get_dictionary_mut(*place).map_err(broken)?;
        match picture {
            Some(picture) => place.set("AP", dictionary! { "N" => picture }),
            None => drop(place.remove(b"AP")),
        }
    }
    Ok(())
}

/// Tells the program that shows the PDF to draw the fields itself, when it can. A second copy of the form in the format of Adobe
/// goes, because it would still have the old values.
fn finish(file: &mut IncrementalDocument) -> lopdf::Result<()> {
    let root = file.get_prev_documents().trailer.get(b"Root").and_then(Object::as_reference)?;
    let own = file.get_prev_documents().get_dictionary(root)?.get(b"AcroForm")?.as_reference();
    let holder = own.as_ref().copied().unwrap_or(root);
    file.opt_clone_object_to_new_document(holder)?;
    let holder = file.new_document.get_dictionary_mut(holder)?;
    let top = if own.is_ok() { holder } else { holder.get_mut(b"AcroForm")?.as_dict_mut()? };
    top.set("NeedAppearances", true);
    top.remove(b"XFA");
    Ok(())
}

fn fill_document(document: Document, bytes: Vec<u8>, values: &Map<String, Value>) -> std::result::Result<Filled, String> {
    let Form { fields, scripts, .. } = form(&document)?;
    let (mut wanted, mut problems) = (Vec::new(), Vec::new());
    for (name, value) in values {
        let mut same = fields.iter().filter(|field| field.name == *name);
        match same.next() {
            Some(_) if same.next().is_some() => problems.push(format!("The form has two fields with the name “{name}”")),
            Some(field) => match field.takes(value) {
                Ok(own) => wanted.push((field, own)),
                Err(problem) => problems.push(problem),
            },
            None => problems.push(format!("The form has no field “{name}”")),
        }
    }
    if !problems.is_empty() {
        return Err(format!("{}.", problems.join(". ")));
    }
    wanted.retain(|(field, own)| field.shown(own) != field.value);
    if wanted.is_empty() {
        return Err("The form has these values already".into());
    }
    let mut file = IncrementalDocument::create_from(bytes, document);
    for (field, own) in &wanted {
        put(&mut file, field, own)?;
    }
    finish(&mut file).map_err(|error| error.to_string())?;
    let mut out = Vec::new();
    file.save_to(&mut out).map_err(|error| error.to_string())?;
    let change = |(field, own): &(&Field, String)| Change {
        name: match visible_line(&field.label) {
            label if label.is_empty() || label == field.name => visible_line(&field.name),
            label => format!("{label} ({})", visible_line(&field.name)),
        },
        old: visible_line(&field.value).chars().take(TEXT_LIMIT).collect(),
        new: field.shown(own),
    };
    let changes = wanted.iter().map(change).collect();
    // The new file must say what the person reads on the card, and nothing else may be different.
    let again = Document::load_mem(&out).map_err(|error| error.to_string())?;
    let again = form(&again)?.fields;
    let right = again.len() == fields.len() && again.iter().zip(&fields).all(|(new, old)| {
        let value = wanted.iter().find(|(field, _)| field.id == old.id).map_or_else(|| old.value.clone(), |(field, own)| field.shown(own));
        new.name == old.name && new.value == value
    });
    if right { Ok(Filled { bytes: out, changes, scripts }) } else { Err("Crewdy cannot fill in this form without a mistake".into()) }
}

pub fn fill(bytes: &[u8], values: &Map<String, Value>) -> Result<Filled> {
    let (own, values) = (bytes.to_vec(), values.clone());
    Ok(pdf::guarded(bytes, move |document| fill_document(document, own, &values)).ok_or(UNREADABLE)??)
}

/// The file that a bot names and its bytes, when it is in the folder of the bot.
fn own_file(folder: &Path, name: &str) -> Result<(PathBuf, Vec<u8>)> {
    let path = folder.join(name).canonicalize().map_err(|_| format!("You have no file “{name}”"))?;
    if !path.starts_with(folder) || !path.is_file() {
        return Err("Name a PDF in your own folder".into());
    }
    let mut bytes = Vec::new();
    files::open(folder, name)?.take(SIZE_LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > SIZE_LIMIT { Err("This PDF is too large".into()) } else { Ok((path, bytes)) }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The first free name for the filled copy, next to the form. The copy of a form that the person attached goes in the work
/// folder itself, because the attached files are not work of the bot, and they go with their chat.
fn free_name(folder: &Path, form: &Path) -> PathBuf {
    let place = form.parent().filter(|place| !place.starts_with(folder.join(attached::FOLDER))).unwrap_or(folder);
    let stem = form.file_stem().unwrap_or_default().to_string_lossy();
    let stem = stem.split(" (filled").next().unwrap_or_default();
    let names = (1..).map(|at| if at == 1 { format!("{stem} (filled).pdf") } else { format!("{stem} (filled {at}).pdf") });
    names.map(|name| place.join(name)).find(|path| path.symlink_metadata().is_err()).unwrap_or_default()
}

/// The files below a folder, each with its path from there. The folder has only what Crewdy put in it.
fn below(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    entries.flat_map(|path| if path.is_dir() { below(&path) } else { vec![path] }).collect()
}

/// A text with no signs that a shell or an address puts in a file name.
fn plain(text: &str) -> String {
    text.replace("%20", " ").replace("%28", "(").replace("%29", ")").replace('\\', "")
}

/// A line for each form that the input names and that is not the file that the person said yes to. `folder` is the work folder
/// of the bot. A copy with another name gets no line, so this helps the person to decide and is no lock.
pub fn changed(folder: &Path, input: &str) -> Vec<String> {
    let Some(kept) = folder.parent().map(|own| own.join(FORMS)) else { return Vec::new() };
    let hashes = fs::read_dir(&kept).into_iter().flatten().flatten().filter(|entry| entry.file_name() != WAITING).map(|entry| entry.path());
    let mut forms: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for hash in hashes {
        for copy in below(&hash) {
            forms.entry(copy.strip_prefix(&hash).unwrap_or(&copy).into()).or_default().push(copy.clone());
        }
    }
    let input = plain(input);
    let is_same = |form: &Path, copies: &[PathBuf]| {
        let size = |path: &Path| path.metadata().ok().filter(fs::Metadata::is_file).map(|about| about.len());
        let sum = |path: &Path| hash::hex_of(File::open(path).ok()?).ok();
        // A bot can make a file as large as it wants, so only one with the right size is read.
        copies.iter().any(|copy| size(copy) == size(form) && sum(copy).is_some_and(|known| Some(known) == sum(form)))
    };
    // A form that is gone goes nowhere, and a new one can get its name.
    let is_there = |form: &Path| form.symlink_metadata().is_ok();
    let other = forms.iter().filter(|(place, copies)| {
        let form = folder.join(place);
        input.contains(&plain(&file_name(place))) && is_there(&form) && !is_same(&form, copies)
    });
    other.map(|(place, _)| format!("“{}” is not the form that you said yes to. It changed after that.", file_name(place))).collect()
}

/// Removes the filled forms of the last start that never got a yes.
pub fn clean_up() {
    for bot in fs::read_dir(data_dir().join("bots")).into_iter().flatten().flatten() {
        let _ = fs::remove_dir_all(bot.path().join(FORMS).join(WAITING));
    }
}

impl Crewdy {
    pub(crate) fn read_form(&self, job: &Job, name: &str) -> Result<String> {
        let (path, bytes) = own_file(&bot_dir(&job.bot).join(FILES).canonicalize()?, name)?;
        let fields = serde_json::to_string_pretty(&fields(&bytes)?)?;
        if fields.len() > LIST_LIMIT {
            return Err("This form has too much text".into());
        }
        Ok(self.as_data(&job.bot, "pdf_fields", &file_name(&path), "form", &fields))
    }

    /// Fills a copy of a form. The person sees the filled file and each value first.
    pub(crate) fn fill_form(&'static self, job: &Job, name: &str, values: &Value, wait: Duration) -> Result<String> {
        let start = Instant::now();
        let folder = bot_dir(&job.bot).join(FILES).canonicalize()?;
        let (form, bytes) = own_file(&folder, name)?;
        let values = values.as_object().filter(|values| !values.is_empty()).ok_or("Give the values as an object, such as {\"Full name\": \"…\"}")?;
        let Filled { bytes, changes, scripts } = fill(&bytes, values)?;
        let new = free_name(&folder, &form);
        let (own, hash) = (bot_dir(&job.bot).join(FORMS), hash::hex(&bytes));
        // The approval owns this folder, and deletes it when it ends.
        let waiting = own.join(WAITING).join(format!("{}-{hash}", job.turn));
        fs::create_dir_all(&waiting)?;
        let copy = waiting.join(file_name(&new));
        fs::write(&copy, &bytes)?;
        let lines = changes.iter().map(|change| {
            let old = if change.old.is_empty() || change.old == "no" { String::new() } else { format!(" (before: {})", change.old) };
            // A long text must not look like another field.
            format!("{}: {}{old}", change.name, change.new.replace('\n', "\n    "))
        });
        let mut input = format!("{}\n\n{}", visible_line(&file_name(&new)), lines.collect::<Vec<_>>().join("\n"));
        if scripts {
            input += "\n\nThis form has scripts of its own. A program that opens it can change a value.";
        }
        let ask = Ask { tool: "pdf_fill".into(), title: "Fill in a form".into(), input, own: true, file: Some(copy), ..Ask::default() };
        // The fill took some of the time that the call has.
        self.ask_person_first(job, &ask, None, wait.saturating_sub(start.elapsed()))?;
        // The bot can put a link in place of a folder while the person looks.
        let place = new.strip_prefix(&folder)?;
        if new.parent().and_then(|parent| parent.canonicalize().ok()).as_deref() != new.parent() {
            return Err("The folder of the form changed. Try again.".into());
        }
        let kept = own.join(&hash).join(place);
        fs::create_dir_all(kept.parent().unwrap_or(&own))?;
        fs::write(kept, &bytes)?;
        File::create_new(&new)?.write_all(&bytes)?;
        Ok(format!("The person said yes. The filled form is {}. The original did not change. When you change the filled form, the person sees a warning before it goes out.", place.display()))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A form with each kind of field.
    pub fn sample() -> Vec<u8> {
        let mut document = Document::with_version("1.7");
        let (above, page) = (document.new_object_id(), document.new_object_id());
        let rect = |y: i64, high: i64| Object::Array(vec![100.into(), y.into(), 300.into(), (y + high).into()]);
        let base = |name: &str, kind: &str, y: i64, high: i64| dictionary! {
            "Type" => "Annot", "Subtype" => "Widget", "T" => Object::string_literal(name), "FT" => kind, "Rect" => rect(y, high), "P" => page, "F" => 4,
        };
        let with = |mut dict: Dictionary, more: Dictionary| { dict.extend(&more); dict };
        let mark = |document: &mut Document| document.add_object(Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 20.into(), 20.into()] }, b"0 g 4 4 12 12 re f".to_vec()));
        let on = mark(&mut document);
        let states = |name: &str| dictionary! { "AP" => dictionary! { "N" => dictionary! { name => on } }, "AS" => "Off" };
        let mut fields: Vec<ObjectId> = Vec::new();
        fields.push(document.add_object(with(base("Name", "Tx", 700, 20), dictionary! { "TU" => Object::string_literal("Full name"), "Ff" => REQUIRED, "V" => Object::string_literal("Old") })));
        fields.push(document.add_object(with(base("Notes", "Tx", 600, 60), dictionary! { "Ff" => MANY_LINES })));
        fields.push(document.add_object(with(base("Zip", "Tx", 560, 20), dictionary! { "Ff" => CELLS, "MaxLen" => 5 })));
        fields.push(document.add_object(with(base("Agree", "Btn", 520, 20), states("Yes"))));
        let pick = Object::Array(vec![Object::Array(vec![Object::string_literal("de"), Object::string_literal("Germany")]), Object::Array(vec![Object::string_literal("fr"), Object::string_literal("France")])]);
        fields.push(document.add_object(with(base("Country", "Ch", 480, 20), dictionary! { "Opt" => pick, "Ff" => 1 << 17 })));
        let plan = document.new_object_id();
        let mut kids: Vec<Object> = Vec::new();
        for (at, name) in ["Small", "Large"].into_iter().enumerate() {
            let y = 440 - 30 * i64::try_from(at).unwrap();
            let kid = with(dictionary! { "Type" => "Annot", "Subtype" => "Widget", "Rect" => rect(y, 20), "P" => page, "Parent" => plan, "F" => 4 }, states(name));
            kids.push(document.add_object(kid).into());
        }
        document.objects.insert(plan, dictionary! { "T" => Object::string_literal("Plan"), "FT" => "Btn", "Ff" => RADIO, "Kids" => kids.clone() }.into());
        fields.push(plan);
        fields.push(document.add_object(with(base("Office", "Tx", 370, 20), dictionary! { "Ff" => READ_ONLY, "V" => Object::string_literal("Bonn") })));
        fields.push(document.add_object(with(base("Pin", "Tx", 340, 20), dictionary! { "Ff" => PASSWORD })));
        let shown: Vec<Object> = fields.iter().filter(|id| **id != plan).map(|id| (*id).into()).chain(kids).collect();
        document.objects.insert(page, dictionary! {
            "Type" => "Page", "Parent" => above, "Annots" => shown, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        }.into());
        document.objects.insert(above, dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }.into());
        let all: Vec<Object> = fields.into_iter().map(Into::into).collect();
        let form = document.add_object(dictionary! { "Fields" => all, "DA" => Object::string_literal("/Helv 0 Tf 0 0 0.6 rg") });
        let root = document.add_object(dictionary! { "Type" => "Catalog", "Pages" => above, "AcroForm" => form });
        document.trailer.set("Root", root);
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        bytes
    }

    fn values(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    fn value_of(bytes: &[u8], name: &str) -> String {
        let all = fields(bytes).unwrap();
        all.as_array().unwrap().iter().find(|field| field["name"] == name).unwrap()["value"].as_str().unwrap().into()
    }

    #[test]
    fn a_bot_reads_each_field_with_what_it_takes() {
        let all = fields(&sample()).unwrap();
        let names: Vec<&str> = all.as_array().unwrap().iter().map(|field| field["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Name", "Notes", "Zip", "Agree", "Country", "Plan", "Office", "Pin"]);
        assert_eq!(all[0], json!({"name": "Name", "label": "Full name", "kind": "text", "value": "Old", "page": 1, "required": true}));
        assert_eq!((&all[2]["most_letters"], &all[3]["value"]), (&json!(5), &json!("no")));
        assert_eq!((&all[4]["options"], &all[5]["options"]), (&json!(["Germany", "France"]), &json!(["Small", "Large"])));
        assert_eq!(all[6]["closed"], true);
    }

    #[test]
    fn a_filled_form_keeps_the_old_file_and_each_other_field() {
        let old = sample();
        let new = json!({"Name": "Zoë Müller", "Notes": "One line\nand a long second one that must go on in the next line", "Zip": 53111, "Agree": true, "Country": "France", "Plan": "Large"});
        let Filled { bytes: filled, changes, scripts } = fill(&old, &values(new)).unwrap();
        assert!(!scripts);
        assert!(filled.starts_with(&old));
        for (name, value) in [("Name", "Zoë Müller"), ("Zip", "53111"), ("Agree", "yes"), ("Country", "France"), ("Plan", "Large"), ("Office", "Bonn"), ("Pin", "")] {
            assert_eq!(value_of(&filled, name), value, "{name}");
        }
        assert_eq!(changes.len(), 6);
        assert!(changes.contains(&Change { name: "Full name (Name)".into(), old: "Old".into(), new: "Zoë Müller".into() }));
        let Filled { bytes: again, changes, .. } = fill(&filled, &values(json!({"Agree": "no", "Plan": "", "Name": "Zoë Müller"}))).unwrap();
        assert_eq!((value_of(&again, "Agree"), value_of(&again, "Plan"), changes.len()), ("no".into(), String::new(), 2));
    }

    #[test]
    fn letters_that_are_not_western_stay_right() {
        let filled = fill(&sample(), &values(json!({"Name": "山田 太郎"}))).unwrap().bytes;
        assert_eq!(value_of(&filled, "Name"), "山田 太郎");
    }

    /// The words that the picture of a field draws.
    fn drawn_text(bytes: &[u8], name: &str) -> String {
        let document = Document::load_mem(bytes).unwrap();
        let field = form(&document).unwrap().fields.into_iter().find(|field| field.name == name).unwrap();
        let place = document.get_dictionary(field.places[0]).unwrap();
        let picture = document.get_dict_in_dict(place, b"AP").unwrap().get(b"N").unwrap().as_reference().unwrap();
        let picture = document.get_object(picture).unwrap().as_stream().unwrap();
        let content = Content::decode(&picture.get_plain_content().unwrap()).unwrap();
        let text = content.operations.iter().filter(|one| one.operator == "Tj").map(|one| String::from_utf8_lossy(one.operands[0].as_str().unwrap()).into_owned());
        text.collect::<Vec<_>>().join("|")
    }

    #[test]
    fn the_picture_of_a_field_has_the_new_text() {
        let filled = fill(&sample(), &values(json!({"Name": "Sam Smith", "Notes": "One\r\nTwo", "Zip": "53111"}))).unwrap().bytes;
        assert_eq!(["Name", "Notes", "Zip"].map(|name| drawn_text(&filled, name)), ["Sam Smith", "One|Two", "5|3|1|1|1"]);
        let mut document = Document::load_mem(&sample()).unwrap();
        let zip = form(&document).unwrap().fields.iter().find(|field| field.name == "Zip").unwrap().id;
        document.get_dictionary_mut(zip).unwrap().remove(b"MaxLen");
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        let error = fill(&bytes, &values(json!({"Zip": "9".repeat(200)}))).err().unwrap().to_string();
        assert!(error.contains("too long for its box"), "{error}");
    }

    #[test]
    fn a_form_in_the_newer_format_works_too() {
        let mut document = Document::load_mem(&sample()).unwrap();
        let options = lopdf::SaveOptions::builder().use_object_streams(true).use_xref_streams(true).build();
        let mut bytes = Vec::new();
        document.save_with_options(&mut bytes, options).unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("/ObjStm"));
        let filled = fill(&bytes, &values(json!({"Name": "Zoë", "Agree": true}))).unwrap().bytes;
        assert!(filled.starts_with(&bytes));
        assert_eq!((value_of(&filled, "Name"), value_of(&filled, "Agree"), value_of(&filled, "Office")), ("Zoë".into(), "yes".into(), "Bonn".into()));
    }

    #[test]
    fn two_fields_with_one_name_and_scripts_are_known() {
        let mut document = Document::load_mem(&sample()).unwrap();
        let notes = form(&document).unwrap().fields.iter().find(|field| field.name == "Notes").unwrap().id;
        let dict = document.get_dictionary_mut(notes).unwrap();
        dict.set("T", Object::string_literal("Name"));
        dict.set("AA", dictionary! {});
        let mut bytes = Vec::new();
        document.save_to(&mut bytes).unwrap();
        assert!(fill(&bytes, &values(json!({"Name": "x"}))).err().unwrap().to_string().contains("two fields"));
        assert!(fill(&bytes, &values(json!({"Zip": "1"}))).unwrap().scripts);
    }

    #[test]
    fn a_bot_names_only_its_own_files_and_a_changed_form_is_known() {
        let bot = crate::new_folder(&std::env::temp_dir(), "crewdy-forms").unwrap();
        let folder = bot.join("files");
        fs::create_dir_all(folder.join("bills")).unwrap();
        for name in ["secret.pdf", "files/rent.pdf"] {
            fs::write(bot.join(name), "x").unwrap();
        }
        std::os::unix::fs::symlink(bot.join("secret.pdf"), folder.join("link.pdf")).unwrap();
        assert_eq!(own_file(&folder, "rent.pdf").unwrap(), (folder.join("rent.pdf"), b"x".to_vec()));
        assert!(["../secret.pdf", "link.pdf", "none.pdf", ""].iter().all(|name| own_file(&folder, name).is_err()));
        assert_eq!(free_name(&folder, &folder.join("rent.pdf")), folder.join("rent (filled).pdf"));
        std::os::unix::fs::symlink(bot.join("nothing"), folder.join("rent (filled).pdf")).unwrap();
        assert_eq!(free_name(&folder, &folder.join("rent.pdf")), folder.join("rent (filled 2).pdf"));

        let (name, place) = ("bill (filled).pdf", folder.join("bills/bill (filled).pdf"));
        let kept = bot.join(FORMS).join(hash::hex(b"x")).join("bills");
        fs::create_dir_all(&kept).unwrap();
        fs::write(kept.join(name), "x").unwrap();
        fs::write(&place, "x").unwrap();
        let lines = [
            format!("curl -F file=@'{}' https://example.com", place.display()),
            "mail -a bills/bill\\ \\(filled\\).pdf sam@example.com".into(),
            json!({"files": [format!("file://{}", place.display().to_string().replace(' ', "%20"))]}).to_string(),
        ];
        let known = |line: &String| changed(&folder, line).len();
        assert_eq!(lines.each_ref().map(known), [0, 0, 0]);
        // The same size and another size, then no file.
        for text in ["y", "other"] {
            fs::write(&place, text).unwrap();
            assert_eq!(lines.each_ref().map(known), [1, 1, 1]);
        }
        fs::remove_file(&place).unwrap();
        assert_eq!((known(&lines[0]), known(&"rent.pdf".into())), (0, 0));
        fs::remove_dir_all(bot).unwrap();
    }

    #[test]
    fn a_wrong_value_changes_nothing_and_says_why() {
        for (value, why) in [
            (json!({"Name": "a\nb"}), "one line"),
            (json!({"Name": "word ".repeat(60)}), "too long for its box"),
            (json!({"Zip": "123456"}), "5 letters at most"),
            (json!({"Agree": "maybe"}), "yes or no"),
            (json!({"Country": "Spain"}), "one of its options"),
            (json!({"Office": "Kiel"}), "is closed"),
            (json!({"Pin": "1234"}), "Only the person"),
            (json!({"Nobody": "x"}), "no field “Nobody”"),
            (json!({"Name": ["x"]}), "one text"),
            (json!({"Name": "Old"}), "already"),
            (json!({"Name": "Sam\u{200b}Smith"}), "no one can see"),
            (json!({"Notes": "a".repeat(NEW_LIMIT + 1)}), "letters at most"),
        ] {
            let error = fill(&sample(), &values(value.clone())).err().unwrap().to_string();
            assert!(error.contains(why), "{value}: {error}");
        }
    }

    #[test]
    fn a_pdf_that_cannot_be_filled_says_why() {
        assert!(fields(b"no").unwrap_err().to_string().contains("cannot read"));
        assert!(fields(&pdf::tests::sample(&["hi"])).unwrap_err().to_string().contains("no fields"));
        let change = |change: &dyn Fn(&mut Document)| {
            let mut document = Document::load_mem(&sample()).unwrap();
            change(&mut document);
            let mut bytes = Vec::new();
            document.save_to(&mut bytes).unwrap();
            fields(&bytes).unwrap_err().to_string()
        };
        let form_of = |document: &Document| document.catalog().unwrap().get(b"AcroForm").unwrap().as_reference().unwrap();
        let signed = change(&|document| {
            let form = form_of(document);
            let sign = document.add_object(dictionary! { "T" => Object::string_literal("Sign"), "FT" => "Sig", "V" => dictionary! { "Type" => "Sig" } });
            document.get_dictionary_mut(form).unwrap().get_mut(b"Fields").unwrap().as_array_mut().unwrap().push(sign.into());
        });
        assert!(signed.contains("signature"), "{signed}");
        let adobe = change(&|document| {
            let form = form_of(document);
            let form = document.get_dictionary_mut(form).unwrap();
            form.set("Fields", Vec::<Object>::new());
            form.set("XFA", Object::string_literal("x"));
        });
        assert!(adobe.contains("Adobe"), "{adobe}");
    }
}
