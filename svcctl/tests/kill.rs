use svcctl::kill::{kill, protected};

#[test]
fn system_processes_are_protected() {
    for name in ["cinnamon", "Xorg", "systemd", "systemd-logind", "csd-power", "pipewire-pulse", "svcctl"] {
        assert!(protected(name), "{name}");
    }
    assert!(!protected("chrome"));
    assert!(!protected("node"));
}

// kill() is called here only with names that no process has: if the protection had a gap,
// real system processes must not suffer
#[test]
fn protected_name_is_refused_before_any_signal() {
    assert_eq!(kill("systemd-no-such-7q4", true).unwrap_err().0, 3);
}

#[test]
fn unknown_program_is_an_error() {
    assert_eq!(kill("no-such-program-7q4", false).unwrap_err().0, 2);
}
