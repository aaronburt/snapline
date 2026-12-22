use rand::RngExt;
use time::OffsetDateTime;

const ALPHANUMERIC: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const NON_AMBIGUOUS: &str = "23456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz";
const DIGITS: &str = "0123456789";
const HEX_LOWER: &str = "0123456789abcdef";
const HEX_UPPER: &str = "0123456789ABCDEF";
const TOKEN_ALPHABET: &str = "abcdefghijklmnopqrstuvwxyz0123456789";
const MAX_REPEAT: usize = 256;

const ADJECTIVES: [&str; 16] = [
    "Amber", "Bold", "Calm", "Clever", "Eager", "Fuzzy", "Gentle", "Happy", "Lucky", "Mellow",
    "Proud", "Quick", "Quiet", "Shiny", "Sunny", "Witty",
];
const ANIMALS: [&str; 16] = [
    "Badger", "Beaver", "Falcon", "Fox", "Gecko", "Heron", "Koala", "Lynx", "Otter", "Owl",
    "Panda", "Puffin", "Rabbit", "Seal", "Tiger", "Wren",
];
const EMOJIS: [&str; 16] = [
    "😀", "😂", "😎", "🙂", "🤖", "👻", "🐱", "🐶", "🦊", "🐼", "🍕", "🍀", "🚀", "⭐", "🔥", "🎉",
];

pub fn random_index(length: usize) -> usize {
    rand::rng().random_range(0..length.max(1))
}

pub fn random_token() -> String {
    repeat_from(TOKEN_ALPHABET, 4)
}

fn repeat_from(alphabet: &str, count: usize) -> String {
    let characters: Vec<char> = alphabet.chars().collect();
    (0..count)
        .map(|_| characters[random_index(characters.len())])
        .collect()
}

fn replace_each(text: &str, token: &str, mut value: impl FnMut(Option<&str>) -> String) -> String {
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(token) {
        output.push_str(&rest[..start]);
        rest = &rest[start + token.len()..];
        let argument = rest
            .strip_prefix('{')
            .and_then(|after| after.split_once('}'));
        match argument {
            Some((argument, after)) => {
                output.push_str(&value(Some(argument)));
                rest = after;
            }
            None => output.push_str(&value(None)),
        }
    }
    output.push_str(rest);
    output
}

fn count(argument: Option<&str>) -> usize {
    argument.map_or(1, |value| {
        value.trim().parse::<usize>().unwrap_or(0).min(MAX_REPEAT)
    })
}

fn environment(names: &[&str]) -> String {
    names
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .unwrap_or_default()
}

fn guid() -> String {
    let mut digits: Vec<char> = repeat_from(HEX_LOWER, 32).chars().collect();
    digits[12] = '4';
    digits[16] = ['8', '9', 'a', 'b'][random_index(4)];
    let text: String = digits.into_iter().collect();
    format!(
        "{}-{}-{}-{}-{}",
        &text[..8],
        &text[8..12],
        &text[12..16],
        &text[16..20],
        &text[20..]
    )
}

pub fn parse(pattern: &str, now: OffsetDateTime) -> String {
    if !pattern.contains('%') {
        return pattern.to_owned();
    }
    let month = now.month().to_string();
    let weekday = now.weekday().to_string();
    let hour = if pattern.contains("%pm") {
        match now.hour() % 12 {
            0 => 12,
            other => other,
        }
    } else {
        now.hour()
    };
    let replacements: [(&str, String); 18] = [
        ("%width", String::new()),
        ("%height", String::new()),
        ("%mon2", month.clone()),
        ("%mon", month),
        ("%yy", format!("{:02}", now.year().rem_euclid(100))),
        ("%y", now.year().to_string()),
        ("%mo", format!("{:02}", u8::from(now.month()))),
        ("%d", format!("{:02}", now.day())),
        ("%h", format!("{hour:02}")),
        ("%mi", format!("{:02}", now.minute())),
        ("%s", format!("{:02}", now.second())),
        ("%ms", format!("{:03}", now.millisecond())),
        ("%wy", now.iso_week().to_string()),
        ("%w2", weekday.clone()),
        ("%w", weekday),
        ("%pm", if now.hour() >= 12 { "PM" } else { "AM" }.to_owned()),
        ("%unix", now.unix_timestamp().to_string()),
        ("%n", "\n".to_owned()),
    ];
    let mut text = pattern.to_owned();
    for (token, value) in &replacements[..17] {
        text = text.replace(token, value);
    }
    text = replace_each(&text, "%ib", |argument| counter_in_base(argument));
    text = replace_each(&text, "%iB", |argument| counter_in_base(argument));
    for token in ["%iAa", "%iaA", "%ia", "%iA", "%ix", "%iX", "%i"] {
        text = replace_each(&text, token, |argument| {
            format!("{:0width$}", 1, width = count(argument))
        });
    }
    text = text.replace(
        "%uln",
        &environment(&["USERDOMAIN", "COMPUTERNAME", "HOSTNAME"]),
    );
    text = text.replace("%un", &environment(&["USERNAME", "USER"]));
    text = text.replace("%cn", &environment(&["COMPUTERNAME", "HOSTNAME"]));
    text = text.replace(replacements[17].0, &replacements[17].1);
    text = replace_each(&text, "%radjective", |_| {
        ADJECTIVES[random_index(ADJECTIVES.len())].to_owned()
    });
    text = replace_each(&text, "%ranimal", |_| {
        ANIMALS[random_index(ANIMALS.len())].to_owned()
    });
    text = replace_each(&text, "%rf", |_| String::new());
    for (token, alphabet) in [
        ("%rna", NON_AMBIGUOUS),
        ("%rn", DIGITS),
        ("%ra", ALPHANUMERIC),
        ("%rx", HEX_LOWER),
        ("%rX", HEX_UPPER),
    ] {
        text = replace_each(&text, token, |argument| {
            repeat_from(alphabet, count(argument))
        });
    }
    text = replace_each(&text, "%guid", |_| guid());
    text = replace_each(&text, "%GUID", |_| guid().to_ascii_uppercase());
    replace_each(&text, "%remoji", |argument| {
        (0..count(argument))
            .map(|_| EMOJIS[random_index(EMOJIS.len())])
            .collect()
    })
}

fn counter_in_base(argument: Option<&str>) -> String {
    let padding = argument
        .and_then(|value| value.split_once(','))
        .map(|(_, padding)| padding);
    format!("{:0width$}", 1, width = count(padding))
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn date_and_time_tokens_expand() {
        let now = datetime!(2026-03-05 14:07:09.042 UTC);
        assert_eq!(
            parse("%y-%yy-%mo-%d %h:%mi:%s.%ms %mon %w2", now),
            "2026-26-03-05 14:07:09.042 March Thursday"
        );
        assert_eq!(parse("%h%pm", now), "02PM");
        assert_eq!(parse("%unix", now), now.unix_timestamp().to_string());
    }

    #[test]
    fn random_tokens_honour_their_length() {
        let now = datetime!(2026-03-05 14:07 UTC);
        assert_eq!(parse("%ra{10}", now).len(), 10);
        assert_eq!(parse("%rn", now).len(), 1);
        assert_eq!(parse("%guid", now).len(), 36);
        assert_eq!(parse("%i{3}", now), "001");
        assert_eq!(parse("100% sure %zz", now), "100% sure %zz");
    }
}
