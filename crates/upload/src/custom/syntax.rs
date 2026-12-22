use serde_json::Value;
use serde_json_path::JsonPath;
use thiserror::Error;
use time::OffsetDateTime;

use super::nameparser;

const MAX_DEPTH: usize = 32;
const ESCAPE: char = '\\';

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TemplateError {
    #[error("The server response is not valid JSON.")]
    InvalidJson,
    #[error("The JSON path in the uploader is not valid.")]
    InvalidPath,
    #[error("The server response is not valid XML.")]
    InvalidXml,
    #[error("The XPath in the uploader is not valid.")]
    InvalidXPath,
    #[error("The regular expression in the uploader is not valid.")]
    InvalidRegex,
    #[error("The uploader uses {{{0}}}, which is not a ShareX function.")]
    UnknownFunction(String),
    #[error("The uploader's {{{0}}} is missing a value.")]
    MissingParameter(&'static str),
    #[error("The uploader uses {{{0}}}, which needs a pop-up that cannot be shown here.")]
    NeedsPrompt(&'static str),
    #[error("The uploader template is nested too deeply.")]
    TooDeep,
}

pub trait Prompter: std::fmt::Debug + Send + Sync {
    fn select(&self, values: &[String]) -> Option<String>;
    fn input(&self, title: &str, default: &str) -> Option<String>;
    fn output(&self, title: &str, text: &str);
}

#[derive(Debug, Clone, Copy)]
pub struct ResponseData<'a> {
    pub text: &'a str,
    pub url: &'a str,
    pub headers: &'a [(String, String)],
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Context<'a> {
    pub file_name: &'a str,
    pub input: &'a str,
    pub response: Option<ResponseData<'a>>,
    pub url_encode: bool,
    pub names: Option<OffsetDateTime>,
    pub prompts: Option<&'a dyn Prompter>,
}

pub fn expand(template: &str, context: &Context<'_>) -> Result<String, TemplateError> {
    let named;
    let template = match context.names {
        Some(now) => {
            named = outside_escapes(template, |segment| nameparser::parse(segment, now));
            named.as_str()
        }
        None => template,
    };
    run(template, Some(context))
}

pub fn validate(template: &str) -> Result<(), TemplateError> {
    run(template, None).map(|_| ())
}

fn outside_escapes(text: &str, replace: impl Fn(&str) -> String) -> String {
    let mut output = String::with_capacity(text.len());
    let mut segment = String::new();
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character == ESCAPE {
            output.push_str(&replace(&segment));
            segment.clear();
            output.push(ESCAPE);
            output.extend(characters.next());
        } else {
            segment.push(character);
        }
    }
    output.push_str(&replace(&segment));
    output
}

fn run(template: &str, context: Option<&Context<'_>>) -> Result<String, TemplateError> {
    let characters: Vec<char> = template.chars().collect();
    let parser = Parser {
        characters,
        context,
    };
    parser.parse(false, 0, 0).map(|(value, _)| value)
}

struct Parser<'a> {
    characters: Vec<char>,
    context: Option<&'a Context<'a>>,
}

impl Parser<'_> {
    fn parse(
        &self,
        function: bool,
        start: usize,
        depth: usize,
    ) -> Result<(String, usize), TemplateError> {
        if depth > MAX_DEPTH {
            return Err(TemplateError::TooDeep);
        }
        let mut output = String::new();
        let mut escaped = false;
        let mut index = start;
        while index < self.characters.len() {
            let character = self.characters[index];
            if !escaped {
                match character {
                    '{' => {
                        let (value, end) = self.parse(true, index + 1, depth + 1)?;
                        output.push_str(&value);
                        index = end + 1;
                        continue;
                    }
                    '}' | '|' => break,
                    ESCAPE => {
                        escaped = true;
                        index += 1;
                        continue;
                    }
                    ':' if function => {
                        let mut parameters = Vec::new();
                        loop {
                            let (value, end) = self.parse(false, index + 1, depth + 1)?;
                            parameters.push(value);
                            index = end;
                            if self.characters.get(index) != Some(&'|') {
                                break;
                            }
                        }
                        return Ok((self.call(&output, &parameters)?, index));
                    }
                    _ => {}
                }
            }
            escaped = false;
            output.push(character);
            index += 1;
        }
        if function {
            return Ok((self.call(&output, &[])?, index));
        }
        Ok((output, index))
    }

    fn call(&self, name: &str, parameters: &[String]) -> Result<String, TemplateError> {
        let name = name.to_ascii_lowercase();
        let (function, minimum) = match name.as_str() {
            "base64" => ("base64", 1),
            "filename" => ("filename", 0),
            "header" => ("header", 1),
            "input" => ("input", 0),
            "inputbox" | "prompt" => ("inputbox", 0),
            "json" => ("json", 1),
            "outputbox" => ("outputbox", 1),
            "random" => ("random", 0),
            "regex" => ("regex", 1),
            "response" => ("response", 0),
            "responseurl" => ("responseurl", 0),
            "select" => ("select", 1),
            "xml" => ("xml", 1),
            _ => return Err(TemplateError::UnknownFunction(name)),
        };
        if parameters.len() < minimum {
            return Err(TemplateError::MissingParameter(function));
        }
        let Some(context) = self.context else {
            return Ok(String::new());
        };
        let first = parameters.first().map_or("", String::as_str);
        let response = context.response;
        let text = response.map_or("", |response| response.text);
        match function {
            "base64" => Ok(base64_encode(parameters.join(":").as_bytes())),
            "filename" => Ok(encoded(context.file_name, context.url_encode)),
            "input" => Ok(encoded(context.input, context.url_encode)),
            "header" => Ok(response
                .and_then(|response| {
                    response
                        .headers
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case(first))
                })
                .map(|(_, value)| value.clone())
                .unwrap_or_default()),
            "response" => Ok(text.to_owned()),
            "responseurl" => Ok(response.map_or_else(String::new, |r| r.url.to_owned())),
            "random" => Ok(match parameters {
                [] => nameparser::random_token(),
                _ => parameters[nameparser::random_index(parameters.len())].clone(),
            }),
            "json" => match parameters {
                [input, path, ..] => json(input, path),
                _ => json(text, first),
            },
            "xml" => match parameters {
                [input, path, ..] => xml(input, path),
                _ => xml(text, first),
            },
            "regex" => match parameters {
                [input, pattern, group, ..] => regex(input, pattern, group),
                [pattern, group] => regex(text, pattern, group),
                _ => regex(text, first, ""),
            },
            "select" => {
                let values: Vec<String> = parameters
                    .iter()
                    .filter(|value| !value.is_empty())
                    .cloned()
                    .collect();
                match (values.as_slice(), context.prompts) {
                    ([], _) => Ok(String::new()),
                    ([only], _) => Ok(only.clone()),
                    (_, Some(prompts)) => Ok(prompts.select(&values).unwrap_or_default()),
                    (_, None) => Err(TemplateError::NeedsPrompt("select")),
                }
            }
            "inputbox" => {
                let title = parameters.first().map_or("Input", String::as_str);
                let default = parameters.get(1).map_or("", String::as_str);
                context
                    .prompts
                    .map(|prompts| prompts.input(title, default).unwrap_or_default())
                    .ok_or(TemplateError::NeedsPrompt("inputbox"))
            }
            "outputbox" => {
                let (title, text) = match parameters {
                    [title, text, ..] => (title.as_str(), text.as_str()),
                    _ => ("", first),
                };
                let title = if title.is_empty() { "Output" } else { title };
                if let Some(prompts) = context.prompts.filter(|_| !text.is_empty()) {
                    prompts.output(title, text);
                }
                Ok(String::new())
            }
            _ => Ok(String::new()),
        }
    }
}

fn encoded(value: &str, url_encode: bool) -> String {
    if url_encode {
        encode_component(value)
    } else {
        value.to_owned()
    }
}

fn json(input: &str, path: &str) -> Result<String, TemplateError> {
    if input.is_empty() || path.is_empty() {
        return Ok(String::new());
    }
    let input = input.trim_start_matches('\u{feff}');
    let value: Value = serde_json::from_str(input).map_err(|_| TemplateError::InvalidJson)?;
    let path = path.trim();
    let path = if path.starts_with('$') {
        path.to_owned()
    } else if path.starts_with('[') {
        format!("${path}")
    } else {
        format!("$.{path}")
    };
    let parsed = JsonPath::parse(&path).map_err(|_| TemplateError::InvalidPath)?;
    Ok(match parsed.query(&value).first() {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(found)) => found.clone(),
        Some(found) => found.to_string(),
    })
}

fn xml(input: &str, path: &str) -> Result<String, TemplateError> {
    if input.is_empty() || path.is_empty() {
        return Ok(String::new());
    }
    let package = sxd_document::parser::parse(input.trim_start_matches('\u{feff}').trim())
        .map_err(|_| TemplateError::InvalidXml)?;
    let document = package.as_document();
    let xpath = sxd_xpath::Factory::new()
        .build(path)
        .ok()
        .flatten()
        .ok_or(TemplateError::InvalidXPath)?;
    let value = xpath
        .evaluate(&sxd_xpath::Context::new(), document.root())
        .map_err(|_| TemplateError::InvalidXPath)?;
    Ok(match value {
        sxd_xpath::Value::Nodeset(nodes) => nodes
            .document_order_first()
            .map(|node| node.string_value())
            .unwrap_or_default(),
        other => other.string(),
    })
}

fn regex(input: &str, pattern: &str, group: &str) -> Result<String, TemplateError> {
    if input.is_empty() || pattern.is_empty() {
        return Ok(String::new());
    }
    let pattern = fancy_regex::Regex::new(pattern).map_err(|_| TemplateError::InvalidRegex)?;
    let Some(captures) = pattern
        .captures(input)
        .map_err(|_| TemplateError::InvalidRegex)?
    else {
        return Ok(String::new());
    };
    let found = if group.is_empty() {
        captures.get(0)
    } else if let Ok(number) = group.parse::<usize>() {
        captures.get(number)
    } else {
        captures.name(group)
    };
    Ok(found.map_or_else(String::new, |found| found.as_str().to_owned()))
}

pub(crate) fn encode_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(char::from(byte));
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        let indexes = [
            first >> 2,
            ((first & 0x03) << 4) | (second >> 4),
            ((second & 0x0f) << 2) | (third >> 6),
            third & 0x3f,
        ];
        for (position, index) in indexes.into_iter().enumerate() {
            if position <= chunk.len() {
                encoded.push(char::from(ALPHABET[usize::from(index)]));
            } else {
                encoded.push('=');
            }
        }
    }
    encoded
}

pub fn migrate_legacy(template: &str) -> String {
    let mut output = String::with_capacity(template.len());
    let mut opening = true;
    let mut characters = template.chars();
    while let Some(character) = characters.next() {
        match character {
            '$' => {
                output.push(if opening { '{' } else { '}' });
                opening = !opening;
            }
            ESCAPE => output.extend(characters.next()),
            '{' | '}' => {
                output.push(ESCAPE);
                output.push(character);
            }
            _ => output.push(character),
        }
    }
    output
}

pub fn has_legacy_token(template: &str) -> bool {
    let lower = template.to_ascii_lowercase();
    [
        "$response",
        "$responseurl",
        "$filename$",
        "$input$",
        "$json:",
        "$xml:",
        "$regex:",
        "$random",
        "$header:",
        "$select:",
        "$prompt",
        "$base64:",
    ]
    .iter()
    .any(|token| lower.contains(token))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_response<'a>(text: &'a str, headers: &'a [(String, String)]) -> Context<'a> {
        Context {
            file_name: "shot one.png",
            input: "a b&c",
            response: Some(ResponseData {
                text,
                url: "https://example.test/final",
                headers,
            }),
            url_encode: false,
            names: None,
            prompts: None,
        }
    }

    fn run_with(template: &str, text: &str) -> Result<String, TemplateError> {
        expand(template, &with_response(text, &[]))
    }

    #[test]
    fn filename_and_input_are_encoded_only_when_asked() {
        let mut context = with_response("", &[]);
        assert_eq!(
            expand("{filename}|{input}", &context),
            Ok("shot one.png".into())
        );
        assert_eq!(expand("{input}", &context), Ok("a b&c".into()));
        context.url_encode = true;
        assert_eq!(
            expand("{filename}/{input}", &context),
            Ok("shot%20one.png/a%20b%26c".into())
        );
    }

    #[test]
    fn escapes_keep_special_characters() {
        assert_eq!(run_with(r"\{a\|b\}\\", ""), Ok(r"{a|b}\".into()));
    }

    #[test]
    fn functions_can_be_nested() {
        let body = r#"{"data":{"html":"<a href=\"https://i.test/x.png\">"}}"#;
        assert_eq!(
            run_with(r#"{regex:{json:data.html}|href="(.+)"|1}"#, body),
            Ok("https://i.test/x.png".into())
        );
        assert_eq!(
            run_with("Basic {base64:user:{response}}", "pass"),
            Ok("Basic dXNlcjpwYXNz".into())
        );
    }

    #[test]
    fn regex_supports_named_groups_and_lookarounds() {
        let body = r#"<a href="https://i.test/a">"#;
        assert_eq!(
            run_with(r#"{regex:href="(?<url>[^"]+)"|url}"#, body),
            Ok("https://i.test/a".into())
        );
        assert_eq!(
            run_with(r#"{regex:(?<=href=")[^"]+(?=")}"#, body),
            Ok("https://i.test/a".into())
        );
        assert_eq!(run_with("{regex:nothing}", body), Ok(String::new()));
        assert_eq!(run_with(r"{regex:a\{3\}}", "xaaax"), Ok("aaa".into()));
    }

    #[test]
    fn xml_reads_an_xpath() {
        let body =
            r#"<?xml version="1.0"?><files><file><url>https://i.test/1</url></file></files>"#;
        assert_eq!(
            run_with("{xml:/files/file[1]/url}", body),
            Ok("https://i.test/1".into())
        );
        assert_eq!(
            run_with("{xml:/a}", "nope <"),
            Err(TemplateError::InvalidXml)
        );
    }

    #[test]
    fn headers_and_the_response_url_are_available() {
        let headers = vec![("Location".to_owned(), "https://i.test/h".to_owned())];
        let context = with_response("", &headers);
        assert_eq!(
            expand("{header:location} {responseurl}", &context),
            Ok("https://i.test/h https://example.test/final".into())
        );
    }

    #[test]
    fn random_picks_one_value() {
        for _ in 0..16 {
            let picked = run_with("{random:a|b}", "").expect("random");
            assert!(picked == "a" || picked == "b");
        }
        assert_eq!(run_with("{random}", "").expect("token").len(), 4);
    }

    #[test]
    fn a_single_choice_needs_no_prompt() {
        assert_eq!(run_with("{select:only}", ""), Ok("only".into()));
        assert_eq!(
            run_with("{select:a|b}", ""),
            Err(TemplateError::NeedsPrompt("select"))
        );
        assert_eq!(
            run_with("{prompt:Title}", ""),
            Err(TemplateError::NeedsPrompt("inputbox"))
        );
        assert_eq!(run_with("{outputbox:hello}", ""), Ok(String::new()));
    }

    #[test]
    fn validation_reports_unknown_and_incomplete_functions() {
        assert_eq!(validate("{json:{response}|a}/{FileName}"), Ok(()));
        assert_eq!(
            validate("{nope}"),
            Err(TemplateError::UnknownFunction("nope".into()))
        );
        assert_eq!(
            validate("{json}"),
            Err(TemplateError::MissingParameter("json"))
        );
        assert_eq!(validate(&"{".repeat(100)), Err(TemplateError::TooDeep));
    }

    #[test]
    fn legacy_syntax_is_migrated_like_sharex() {
        assert_eq!(migrate_legacy("$json:data.url$"), "{json:data.url}");
        assert_eq!(migrate_legacy("a{b}$filename$"), r"a\{b\}{filename}");
        assert!(has_legacy_token("$json:url$"));
        assert!(!has_legacy_token("$.data.url"));
    }

    #[derive(Debug, Default)]
    struct Answers(std::sync::Mutex<Vec<String>>);

    impl Prompter for Answers {
        fn select(&self, values: &[String]) -> Option<String> {
            values.last().cloned()
        }

        fn input(&self, title: &str, default: &str) -> Option<String> {
            (title != "cancel").then(|| format!("{title}={default}"))
        }

        fn output(&self, title: &str, text: &str) {
            if let Ok(mut shown) = self.0.lock() {
                shown.push(format!("{title}:{text}"));
            }
        }
    }

    #[test]
    fn pop_ups_supply_their_answers() {
        let answers = Answers::default();
        let context = Context {
            prompts: Some(&answers),
            ..with_response("done", &[])
        };
        assert_eq!(
            expand(
                "{select:a|b}/{inputbox:T|d}/{prompt:cancel}/{outputbox:{response}}",
                &context
            ),
            Ok("b/T=d//".into())
        );
        assert_eq!(answers.0.lock().expect("shown").as_slice(), ["Output:done"]);
    }
}
