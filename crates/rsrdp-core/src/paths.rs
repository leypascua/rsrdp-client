pub fn safe_component(name: &str) -> bool {
    if name.is_empty() || name.ends_with([' ', '.']) {
        return false;
    }
    if name.chars().any(|c| c.is_control() || r#"\/:*?"<>|"#.contains(c)) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") && !reserved_port(&stem)
}

fn reserved_port(stem: &str) -> bool {
    let Some(number) = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")) else {
        return false;
    };
    number.chars().count() == 1 && "123456789¹²³".contains(number)
}

#[test]
fn rejects_devices_and_traversal() {
    for name in ["..", r"..\folder", "con.txt", "LPT²", "a:b", "x/../y"] {
        assert!(!safe_component(name));
    }
    assert!(safe_component("documents"));
}
