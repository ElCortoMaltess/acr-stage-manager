//! Strict parser and validator for `rsm-manager://install/<stage_id>` deep-links
//! (ready for ACR Daily 0.12 partnership and Windows custom protocol invocation).
//!
//! Security contract:
//! - Strictly validates `rsm-manager://install/<stage_id>` with `[a-z0-9_-]{1,64}` IDs only.
//! - Rejects query strings, fragments, percent-encoding, extra path segments, uppercase,
//!   path traversal, whitespace, control bytes, and shell metacharacters.
//! - Never initiates a download automatically: deep-links always open the verified catalog
//!   stage with explicit user confirmation before downloading.

use std::fmt;

pub const DEEP_LINK_SCHEME: &str = "rsm-manager://";
pub const MAX_DEEP_LINK_LEN: usize = 160;
pub const MAX_STAGE_ID_LEN: usize = 64;

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum DeepLinkAction {
    InstallStage { stage_id: String },
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum DeepLinkError {
    MissingUriValue,
    TooLong(usize),
    UnsafeCharacters,
    InvalidScheme,
    UnsupportedAction(String),
    InvalidStageId(String),
}

impl fmt::Display for DeepLinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingUriValue => write!(f, "--uri requires a rsm-manager://install/<stage_id> value"),
            Self::TooLong(n) => write!(f, "deep-link URI exceeds maximum length ({n} > {MAX_DEEP_LINK_LEN})"),
            Self::UnsafeCharacters => write!(f, "deep-link URI contains disallowed characters, query, fragment, or encoding"),
            Self::InvalidScheme => write!(f, "deep-link URI must start with rsm-manager://"),
            Self::UnsupportedAction(a) => write!(f, "unsupported deep-link action '{a}' (expected 'install')"),
            Self::InvalidStageId(id) => write!(
                f,
                "invalid stage_id '{id}': must be 1..={MAX_STAGE_ID_LEN} characters matching [a-z0-9_-]"
            ),
        }
    }
}

impl std::error::Error for DeepLinkError {}

/// Strict allowlist check for deep-link stage identifiers: `[a-z0-9_-]{1,64}` only.
pub fn is_valid_deep_link_stage_id(stage_id: &str) -> bool {
    !stage_id.is_empty()
        && stage_id.len() <= MAX_STAGE_ID_LEN
        && stage_id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Parse and strictly validate a `rsm-manager://install/<stage_id>` deep-link URI.
pub fn parse_deep_link(raw: &str) -> Result<DeepLinkAction, DeepLinkError> {
    if raw.len() > MAX_DEEP_LINK_LEN {
        return Err(DeepLinkError::TooLong(raw.len()));
    }
    if !raw.is_ascii()
        || raw.bytes().any(|b| {
            b.is_ascii_control()
                || b.is_ascii_whitespace()
                || matches!(
                    b,
                    b'?' | b'#' | b'%' | b'\\' | b'"' | b'\'' | b'`' | b'|' | b'&' | b';' | b'$'
                        | b'<' | b'>' | b'{' | b'}'
                )
        })
    {
        return Err(DeepLinkError::UnsafeCharacters);
    }

    let prefix_len = DEEP_LINK_SCHEME.len();
    if raw.len() < prefix_len || !raw[..prefix_len].eq_ignore_ascii_case(DEEP_LINK_SCHEME) {
        return Err(DeepLinkError::InvalidScheme);
    }

    let rest = &raw[prefix_len..];
    let Some((action, tail)) = rest.split_once('/') else {
        return Err(DeepLinkError::UnsupportedAction(rest.to_string()));
    };
    if action != "install" {
        return Err(DeepLinkError::UnsupportedAction(action.to_string()));
    }

    // Permit at most one trailing slash (`rsm-manager://install/<stage_id>/`), never nested segments.
    let stage_id = tail.strip_suffix('/').unwrap_or(tail);
    if stage_id.contains('/') || !is_valid_deep_link_stage_id(stage_id) {
        return Err(DeepLinkError::InvalidStageId(stage_id.to_string()));
    }

    Ok(DeepLinkAction::InstallStage {
        stage_id: stage_id.to_string(),
    })
}

/// Extract an optional deep-link action from process CLI arguments.
/// Supports:
/// - `rsm-manager --uri "rsm-manager://install/<stage_id>"`
/// - `rsm-manager --uri=rsm-manager://install/<stage_id>`
/// - `rsm-manager rsm-manager://install/<stage_id>` (Windows custom URI protocol invocation)
pub fn parse_cli_deep_link(args: &[String]) -> Result<Option<DeepLinkAction>, DeepLinkError> {
    let mut i = 1usize;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--uri" {
            let Some(val) = args.get(i + 1) else {
                return Err(DeepLinkError::MissingUriValue);
            };
            return parse_deep_link(val).map(Some);
        }
        if let Some(val) = arg.strip_prefix("--uri=") {
            return parse_deep_link(val).map(Some);
        }
        if arg.len() >= DEEP_LINK_SCHEME.len()
            && arg[..DEEP_LINK_SCHEME.len()].eq_ignore_ascii_case(DEEP_LINK_SCHEME)
        {
            return parse_deep_link(arg).map(Some);
        }
        i += 1;
    }
    Ok(None)
}

/// Returns true if CLI argument at `idx` belongs to `--uri <val>`, `--uri=<val>`, or a `rsm-manager://` URI.
pub fn is_uri_cli_arg(args: &[String], idx: usize) -> bool {
    let Some(arg) = args.get(idx) else {
        return false;
    };
    if arg == "--uri" || arg.starts_with("--uri=") {
        return true;
    }
    if idx > 1 && args.get(idx - 1).is_some_and(|prev| prev == "--uri") {
        return true;
    }
    arg.len() >= DEEP_LINK_SCHEME.len()
        && arg[..DEEP_LINK_SCHEME.len()].eq_ignore_ascii_case(DEEP_LINK_SCHEME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_install_deep_links_and_cli_forms() {
        assert_eq!(
            parse_deep_link("rsm-manager://install/es5_bozouls"),
            Ok(DeepLinkAction::InstallStage {
                stage_id: "es5_bozouls".to_string()
            })
        );
        assert_eq!(
            parse_deep_link("rsm-manager://install/causses-ss1/"),
            Ok(DeepLinkAction::InstallStage {
                stage_id: "causses-ss1".to_string()
            })
        );
        assert_eq!(
            parse_deep_link("RSM-MANAGER://install/pl_stage_01"),
            Ok(DeepLinkAction::InstallStage {
                stage_id: "pl_stage_01".to_string()
            })
        );

        let args_flag = vec![
            "rsm-manager.exe".to_string(),
            "--uri".to_string(),
            "rsm-manager://install/es1-shakedown".to_string(),
        ];
        assert_eq!(
            parse_cli_deep_link(&args_flag),
            Ok(Some(DeepLinkAction::InstallStage {
                stage_id: "es1-shakedown".to_string()
            }))
        );
        assert!(is_uri_cli_arg(&args_flag, 1));
        assert!(is_uri_cli_arg(&args_flag, 2));

        let args_eq = vec![
            "rsm-manager.exe".to_string(),
            "--uri=rsm-manager://install/es2_rally".to_string(),
        ];
        assert_eq!(
            parse_cli_deep_link(&args_eq),
            Ok(Some(DeepLinkAction::InstallStage {
                stage_id: "es2_rally".to_string()
            }))
        );

        let args_pos = vec![
            "rsm-manager.exe".to_string(),
            "rsm-manager://install/es3_causses".to_string(),
        ];
        assert_eq!(
            parse_cli_deep_link(&args_pos),
            Ok(Some(DeepLinkAction::InstallStage {
                stage_id: "es3_causses".to_string()
            }))
        );
    }

    #[test]
    fn rejects_unsafe_or_malformed_deep_links() {
        let bad_cases = [
            "https://rallystudiomaker.com/install/es5",
            "rsm-manager://remove/es5",
            "rsm-manager://install/",
            "rsm-manager://install/ES5_UPPER",
            "rsm-manager://install/stage.with.dot",
            "rsm-manager://install/../etc/passwd",
            "rsm-manager://install/a/b",
            "rsm-manager://install/es5?download=1",
            "rsm-manager://install/es5#frag",
            "rsm-manager://install/es5%20bad",
            "rsm-manager://install/es5;calc",
            "rsm-manager://install/es5 bad",
            "rsm-manager://install/es5\"quote",
        ];
        for raw in bad_cases {
            assert!(
                parse_deep_link(raw).is_err(),
                "expected deep-link '{raw}' to be rejected"
            );
        }

        let too_long_id = format!("rsm-manager://install/{}", "a".repeat(65));
        assert!(parse_deep_link(&too_long_id).is_err());

        let missing_val = vec!["rsm-manager.exe".to_string(), "--uri".to_string()];
        assert_eq!(parse_cli_deep_link(&missing_val), Err(DeepLinkError::MissingUriValue));
    }
}
