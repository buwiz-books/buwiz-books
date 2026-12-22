use std::path::Path;

use laravel::foundation::Application;

/// A `workspacePath(slug, '/...')` call in the front end.
struct Call {
    location: String,
    /// The HTTP method, when the call shows it.
    method: Option<String>,
    /// The path's segments; `None` for one the page fills in, which can be an ID or a fixed word.
    segments: Vec<Option<String>>,
}

#[laravel::test]
async fn every_workspace_url_in_the_front_end_has_a_route(app: Application) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/js");
    let mut calls = Vec::new();
    collect(&root, &mut calls);
    assert!(calls.len() > 150, "found only {} calls", calls.len());

    let missing: Vec<String> = calls
        .iter()
        .filter(|call| {
            !app.routes().iter().any(|route| {
                call.method
                    .as_ref()
                    .is_none_or(|method| route.methods.iter().any(|m| m == method || m == "ANY"))
                    && matches(&route.uri, &call.segments)
            })
        })
        .map(|call| {
            let path: Vec<&str> = call.segments.iter().map(|s| s.as_deref().unwrap_or("*")).collect();
            format!(
                "{} {} /{}",
                call.location,
                call.method.as_deref().unwrap_or("ANY"),
                path.join("/")
            )
        })
        .collect();
    assert!(missing.is_empty(), "no route for:\n{}", missing.join("\n"));
}

fn matches(uri: &str, segments: &[Option<String>]) -> bool {
    let route: Vec<&str> = uri.split('/').filter(|s| !s.is_empty()).collect();
    route.len() == segments.len()
        && route
            .iter()
            .zip(segments)
            .all(|(part, segment)| part.starts_with('{') || segment.as_deref().is_none_or(|s| s == *part))
}

fn collect(dir: &Path, calls: &mut Vec<Call>) {
    for entry in std::fs::read_dir(dir).expect("read front end") {
        let path = entry.expect("dir entry").path();
        let name = path.to_string_lossy().into_owned();
        if path.is_dir() {
            collect(&path, calls);
        } else if (name.ends_with(".ts") || name.ends_with(".tsx")) && !name.contains(".test.") {
            let source = std::fs::read_to_string(&path).expect("read source file");
            for (start, marker) in source.match_indices("workspacePath(") {
                let Some(path) = path_argument(&source[start + marker.len()..]) else {
                    continue;
                };
                let mut segments = vec![Some("w".to_owned()), None];
                segments.extend(path);
                calls.push(Call {
                    location: format!("{name}:{}", source[..start].matches('\n').count() + 1),
                    method: method(&source, start),
                    segments,
                });
            }
        }
    }
}

/// The segments of the literal second argument, without its query.
fn path_argument(arguments: &str) -> Option<Vec<Option<String>>> {
    let (slug, rest) = arguments.split_once(',')?;
    if slug.contains(['(', ')']) {
        return None;
    }
    let rest = rest.trim_start();
    let quote = rest.chars().next().filter(|c| "'\"`".contains(*c))?;
    let mut path = String::new();
    let mut depth = 0;
    for c in rest[1..].chars() {
        match c {
            '{' if depth > 0 || path.ends_with('$') => depth += 1,
            '}' if depth > 0 => depth -= 1,
            c if depth == 0 && (c == quote || c == '?' || c == '#') => break,
            c if depth == 0 => path.push(c),
            _ => {}
        }
    }
    Some(
        path.split('/')
            .filter(|s| !s.is_empty())
            .map(|s| (!s.contains('$')).then(|| s.to_owned()))
            .collect(),
    )
}

fn method(source: &str, start: usize) -> Option<String> {
    let before = source[..start].trim_end().strip_suffix('(')?;
    let verb = before.rsplit(|c: char| !c.is_alphanumeric()).next()?;
    match verb {
        "get" | "post" | "put" | "patch" | "delete" => Some(verb.to_uppercase()),
        "visit" => Some("GET".to_owned()),
        "fetch" => {
            let options = &source[start..];
            let end = options.find(';').unwrap_or(options.len());
            Some(match options[..end].split_once("method: '") {
                Some((_, rest)) => rest.split('\'').next()?.to_owned(),
                None => "GET".to_owned(),
            })
        }
        _ => None,
    }
}
