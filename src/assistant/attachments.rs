use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    kind: String,
    label: String,
    // Request middleware normalizes blank draft fields to null.
    data: BTreeMap<String, Option<String>>,
}

pub fn validate_snapshots(context: &[Snapshot]) -> laravel::Result<()> {
    if context.len() > 12
        || context.iter().any(|item| {
            item.kind.trim().is_empty() || item.label.trim().is_empty() || item.data.is_empty() || item.data.len() > 32
        })
        || serde_json::to_vec(context)?.len() > 24_576
    {
        laravel::abort!(422, "Invalid snapshot context");
    }
    Ok(())
}

pub fn decode_images(images: &[String]) -> laravel::Result<Vec<(&'static str, Vec<u8>)>> {
    if images.len() > 4 || images.iter().map(String::len).sum::<usize>() > 1_500_000 {
        laravel::abort!(422, "Images exceed the attachment limit");
    }
    images
        .iter()
        .map(|image| {
            let Some((prefix, encoded)) = image.split_once(',') else {
                laravel::abort!(422, "Invalid image");
            };
            let Ok(bytes) = STANDARD.decode(encoded) else {
                laravel::abort!(422, "Invalid image encoding");
            };
            let mime = match prefix {
                "data:image/png;base64" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
                "data:image/jpeg;base64" if bytes.starts_with(b"\xff\xd8\xff") => "image/jpeg",
                _ => laravel::abort!(422, "Attach a PNG or JPEG image"),
            };
            Ok((mime, bytes))
        })
        .collect()
}
