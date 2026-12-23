use std::error::Error;

/// Every message in an error's source chain, outermost first.
pub fn chain(error: &(dyn Error + 'static)) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message = format!("{message}: {cause}");
        source = cause.source();
    }
    message
}

const SIGN_IN: &str = "Sign-in was rejected. Check the username and password. For a domain account use \
     DOMAIN\\user; for a Microsoft account use the email address.";

const CAUSES: &[(&str, &str)] = &[
    ("saved password", "The saved password couldn't be read. Enter it again."),
    ("logondenied", SIGN_IN),
    ("logon_failure", SIGN_IN),
    ("0xc000006d", SIGN_IN),
    ("credssp", SIGN_IN),
    ("certificate", "The server certificate was not trusted."),
    ("failed to lookup", "That host name could not be found."),
    ("refused", "The host refused the connection. Check that Remote Desktop is enabled."),
    ("timed out", "The host did not respond. Check the address and your network."),
    ("unreachable", "The host is unreachable. Check your network."),
    ("negotiation failure", "The host does not accept this security mode."),
];

/// A readable explanation of a connection error.
pub fn describe(detail: &str) -> &'static str {
    let lower = detail.to_lowercase();
    let cause = CAUSES.iter().find(|(needle, _)| lower.contains(needle));
    cause.map_or("The remote session ended unexpectedly.", |(_, message)| message)
}

#[test]
fn explains_common_failures() {
    assert_eq!(describe("[CredSSP @ x] CredSSP: LogonDenied"), SIGN_IN);
    assert!(describe("tcp connect: Connection refused (os error 111)").contains("refused"));
    assert!(describe("something odd").contains("unexpectedly"));
}
