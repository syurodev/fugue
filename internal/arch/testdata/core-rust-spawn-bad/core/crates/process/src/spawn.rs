pub fn start() {
    std::process::Command::new("git");
    tokio::process::Command::new("claude");
    let _ = names.map(Command::new);
    use std::process::Command as Child;
    // Command::new in a comment.
    let _ = "Command::new(";
    RunCommand::new();
}

#[cfg(test)]
mod tests {
    fn helper() {
        Command::new("mkfifo");
    }
}
