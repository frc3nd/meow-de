pub fn handle_module_changes(changes: Vec<(String, String)>) {
    for (id, change) in changes {
        let action = match change.as_str() {
            "added" => "check dependencies",
            "removed" => "check for unused dependencies",
            "updated" | "changed" => "recheck dependencies",
            _ => {
                eprintln!("{id}: ignoring unknown change {change:?}");
                continue;
            }
        };
        eprintln!("{id}: {change} ({action})");
    }
}
