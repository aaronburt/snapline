use std::path::Path;
use std::process::{Command, Stdio};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum TrashError {
    #[error("The file could not be moved to the trash: {0}")]
    Failed(String),
}

pub fn recycle(path: &Path) -> Result<(), TrashError> {
    let status = Command::new("gio")
        .arg("trash")
        .arg("--")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| TrashError::Failed(error.to_string()))?;
    if status.success() {
        Ok(())
    } else {
        Err(TrashError::Failed(format!(
            "gio trash exited with {status}"
        )))
    }
}

pub fn confirm(message: &str) -> Option<bool> {
    for (program, arguments) in confirm_commands(message) {
        match Command::new(program)
            .args(&arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) => return Some(status.success()),
            Err(_) => continue,
        }
    }
    None
}

fn confirm_commands(message: &str) -> [(&'static str, Vec<String>); 2] {
    [
        (
            "zenity",
            vec![
                "--question".to_owned(),
                "--title=SnapLine".to_owned(),
                format!("--text={message}"),
            ],
        ),
        (
            "kdialog",
            vec![
                "--title".to_owned(),
                "SnapLine".to_owned(),
                "--yesno".to_owned(),
                message.to_owned(),
            ],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_is_passed_as_one_argument_to_each_tool() {
        let commands = confirm_commands("Delete \"a b\"; rm -rf /?");
        assert_eq!(commands[0].0, "zenity");
        assert_eq!(commands[0].1[2], "--text=Delete \"a b\"; rm -rf /?");
        assert_eq!(commands[1].0, "kdialog");
        assert_eq!(commands[1].1[3], "Delete \"a b\"; rm -rf /?");
    }
}
