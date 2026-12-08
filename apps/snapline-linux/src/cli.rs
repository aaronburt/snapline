#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Args {
    pub action: Option<String>,
    pub autostart: bool,
}

impl Args {
    pub fn from_env() -> Self {
        Self::parse(std::env::args().skip(1))
    }

    pub fn parse<I, S>(arguments: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let values: Vec<String> = arguments
            .into_iter()
            .map(|value| value.as_ref().to_owned())
            .collect();
        let mut args = Self::default();
        let mut index = 0;
        while index < values.len() {
            match values[index].as_str() {
                "--autostart" => args.autostart = true,
                "--action" => {
                    index += 1;
                    if let Some(value) = values.get(index) {
                        args.action = Some(value.clone());
                    }
                }
                _ => {}
            }
            index += 1;
        }
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_and_autostart_are_read() {
        let args = Args::parse(["--autostart", "--action", "capture_screen"]);
        assert!(args.autostart);
        assert_eq!(args.action.as_deref(), Some("capture_screen"));
    }

    #[test]
    fn a_trailing_action_flag_is_ignored() {
        assert_eq!(Args::parse(["--action"]), Args::default());
        assert_eq!(Args::parse(["--unknown", "x"]), Args::default());
    }
}
