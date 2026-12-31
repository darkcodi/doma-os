//! What the JSON files of Firefox have in common. How deep they can go is a limit of `serde_json`, and how large one of [`File`](crate::File).

use crate::Trouble;
use serde_json::{Map, Value as Json};

/// All of these files are one object.
pub(crate) fn read(file: &[u8]) -> Result<Json, Trouble> {
    let json: Json = serde_json::from_slice(file).map_err(|_| Trouble::Damaged)?;
    json.is_object().then_some(json).ok_or(Trouble::UnknownForm)
}

pub(crate) fn write(json: &Json) -> Vec<u8> {
    json.to_string().into_bytes()
}

pub(crate) fn text<'a>(json: &'a Json, name: &str) -> Option<&'a str> {
    json.get(name)?.as_str()
}

/// Whether it says `true` there. JavaScript takes other things for true as well, and Firefox writes none of them.
pub(crate) fn is(json: &Json, name: &str) -> bool {
    json.get(name) == Some(&Json::Bool(true))
}

/// The object with this name. A missing one is made, and one of another kind is a form that nobody knows.
pub(crate) fn inside<'a>(
    json: &'a mut Json,
    name: &str,
) -> Result<&'a mut Map<String, Json>, Trouble> {
    let inner = object(json)?
        .entry(name)
        .or_insert_with(|| Json::Object(Map::new()));
    object(inner)
}

/// Every text in a list, or `None` if something in it is none.
pub(crate) fn texts(json: &Json) -> Option<Vec<String>> {
    let list = json.as_array()?.iter();
    list.map(|one| one.as_str().map(String::from)).collect()
}

pub(crate) fn object(json: &mut Json) -> Result<&mut Map<String, Json>, Trouble> {
    json.as_object_mut().ok_or(Trouble::UnknownForm)
}
