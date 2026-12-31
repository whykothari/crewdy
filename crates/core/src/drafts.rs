//! The message that a bot wants to send through an app, as fields that the person can change before it goes out. The person
//! sees each field of the input, and Crewdy sends exactly what the card shows.

use crate::{Result, outgoing};
use crate::redact::redact;
use crewdy_protocol::Field;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// What a person reads first in a message, and what they read last. The rest is between them.
const FIRST: [&str; 9] = ["to", "recipient", "recipients", "channel", "channel_id", "cc", "bcc", "subject", "title"];
const LAST: [&str; 5] = ["body", "text", "message", "content", "html"];

/// The text of a value that the person can change: a text, or a list of texts with commas between them.
fn text(value: &Value) -> Option<String> {
    if let Value::String(text) = value {
        return Some(text.clone());
    }
    let items: Vec<&str> = value.as_array()?.iter().map(Value::as_str).collect::<Option<_>>()?;
    // A comma in an item would make two items of it.
    items.iter().all(|item| !item.contains([',', '\n']) && !item.trim().is_empty()).then(|| items.join(", "))
}

fn place(name: &str) -> usize {
    let name = name.to_lowercase();
    let first = FIRST.iter().position(|known| *known == name);
    first.or_else(|| LAST.iter().position(|known| *known == name).map(|at| FIRST.len() + 1 + at)).unwrap_or(FIRST.len())
}

/// Each field of an input, in the order of a message. With `open`, a private detail in it is not hidden.
pub fn fields(input: &Value, open: bool) -> Vec<Field> {
    let mut fields: Vec<Field> = input
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, value)| {
            let editable = text(value);
            let fixed = editable.is_none();
            let whole = editable.unwrap_or_else(|| value.to_string());
            let masked = outgoing::mask(&redact(&whole));
            let hidden = !open && masked != whole;
            Field { name: name.clone(), value: if hidden { masked } else { whole }, fixed, hidden }
        })
        .collect();
    fields.sort_by_key(|field| place(&field.name));
    fields
}

/// The input with the texts that the person changed. `schema` is the one of the tool.
pub fn change(input: &Value, changes: &BTreeMap<String, String>, schema: &Value) -> Result<Value> {
    let mut all: Map<String, Value> = input.as_object().cloned().unwrap_or_default();
    for (name, wanted) in changes {
        let old = all.get(name).ok_or("This message has no such field")?;
        if text(old).ok_or("Crewdy cannot change this field")? == *wanted {
            continue;
        }
        let new = if old.is_string() {
            Value::String(wanted.clone())
        } else {
            wanted.split([',', '\n']).map(str::trim).filter(|item| !item.is_empty()).collect()
        };
        let needed = schema["required"].as_array().is_some_and(|names| names.iter().any(|known| known == name.as_str()));
        // An app reads an empty text as a wrong address. With no field, there is none.
        if !needed && (new == "" || new.as_array().is_some_and(Vec::is_empty)) {
            all.remove(name);
            continue;
        }
        check(name, &new, &schema["properties"][name])?;
        all.insert(name.clone(), new);
    }
    Ok(Value::Object(all))
}

/// Checks a text or a list of texts with the common words of a JSON schema. The app itself checks the rest.
fn check(name: &str, value: &Value, schema: &Value) -> Result<()> {
    let wrong = |why: String| Err(format!("{name}: {why}").into());
    if schema["enum"].as_array().is_some_and(|known| !known.contains(value)) {
        let known: Vec<String> = schema["enum"].as_array().into_iter().flatten().map(|value| value.as_str().map_or_else(|| value.to_string(), Into::into)).collect();
        return wrong(format!("Use one of these: {}", known.join(", ")));
    }
    let (size, least, most, what) = match value {
        Value::Array(items) => {
            for item in items {
                check(name, item, &schema["items"])?;
            }
            (items.len(), "minItems", "maxItems", "entries")
        }
        _ => (value.as_str().unwrap_or_default().chars().count(), "minLength", "maxLength", "characters"),
    };
    if let Some(least) = schema[least].as_u64().filter(|least| (size as u64) < *least) {
        return wrong(if size == 0 { "This cannot be empty".into() } else { format!("Use {least} {what} or more") });
    }
    if let Some(most) = schema[most].as_u64().filter(|most| size as u64 > *most) {
        return wrong(format!("Use {most} {what} or fewer"));
    }
    let address = |text: &str| text.split_once('@').is_some_and(|(who, site)| !who.is_empty() && !site.is_empty() && !text.contains(char::is_whitespace));
    if schema["format"] == "email" && !value.as_str().is_some_and(address) {
        return wrong("This is no email address".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn changed(input: &Value, changes: &[(&str, &str)], schema: &Value) -> Result<Value> {
        change(input, &changes.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect(), schema)
    }

    #[test]
    fn the_fields_have_the_order_of_a_message_and_hide_a_card_number() {
        let input = json!({"body": "Use 4111 1111 1111 1111", "subject": "Hi", "to": ["a@x.example", "b@x.example"], "draft": false, "cc": ["Doe, Sam"]});
        let shown = fields(&input, false);
        assert_eq!(shown.iter().map(|field| field.name.as_str()).collect::<Vec<_>>(), ["to", "cc", "subject", "draft", "body"]);
        assert_eq!((shown[0].value.as_str(), shown[0].fixed), ("a@x.example, b@x.example", false));
        assert!(shown[1].fixed && shown[3].fixed && shown[3].value == "false");
        assert_eq!((shown[4].value.as_str(), shown[4].hidden), ("Use •••• •••• •••• 1111", true));
        assert_eq!(fields(&input, true)[4], Field { name: "body".into(), value: "Use 4111 1111 1111 1111".into(), ..Field::default() });
        assert!(fields(&Value::Null, false).is_empty());
    }

    #[test]
    fn only_what_the_person_changed_is_different() {
        let input = json!({"to": ["a@x.example"], "subject": "Hi", "body": "Hello", "count": 2});
        let schema = json!({"required": ["to", "body"], "properties": {
            "to": {"type": "array", "minItems": 1, "items": {"type": "string", "format": "email"}}, "body": {"type": "string", "maxLength": 10}}});
        assert_eq!(changed(&input, &[("to", "a@x.example"), ("body", "Hello")], &schema).unwrap(), input);
        let new = changed(&input, &[("to", " b@x.example,\nc@x.example, "), ("body", "Bye"), ("subject", "")], &schema).unwrap();
        assert_eq!(new, json!({"to": ["b@x.example", "c@x.example"], "body": "Bye", "count": 2}));
        // A text that the tool needs stays, also when it is empty.
        assert_eq!(changed(&input, &[("body", "")], &schema).unwrap()["body"], "");
        for (name, text) in [("to", "sam"), ("to", ""), ("body", "Much too long"), ("count", "3"), ("bcc", "d@x.example")] {
            assert!(changed(&input, &[(name, text)], &schema).is_err(), "{name}: {text}");
        }
        assert!(changed(&json!({"kind": "a"}), &[("kind", "c")], &json!({"properties": {"kind": {"enum": ["a", "b"]}}})).unwrap_err().to_string().ends_with("a, b"));
    }
}
