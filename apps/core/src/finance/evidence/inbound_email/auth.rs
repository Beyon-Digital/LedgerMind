//! Sender authentication for email-in: the receiving mailbox provider's
//! `Authentication-Results` header (RFC 8601), read and judged here.
//!
//! The worker pulls mail over IMAP, long after the SMTP session, so it cannot
//! check SPF itself (that needs the connecting address) and does not fetch
//! DKIM keys. It trusts exactly one thing: the topmost `Authentication-Results`
//! header, and only when its authserv-id is the one the operator configured
//! for the receiving provider (`INBOUND_EMAIL_AUTHSERV_ID`). The provider adds
//! that header last and strips copies that claim its id, so a header a sender
//! wrote further down is never consulted.
//!
//! A message passes when that header records `dkim=pass` for a signing domain,
//! or `spf=pass` for an envelope sender domain, that is aligned with the From
//! domain: the same domain, or a parent of it (`example.com` signs for
//! `billing.example.com`). A single-label domain never aligns.
//!
//! Comments and quoted strings never count. A resinfo is tokenised outside
//! quoted strings (so `"a@vendor.com x"@attacker.com` stays one value), and a
//! property value that carries a quote or a backslash is ignored outright:
//! the domain a check vouched for is read only from a plain value, and only
//! when it is a well-formed domain name.

/// Which check produced the aligned pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    Dkim,
    Spf,
}

impl AuthMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Dkim => "dkim",
            Self::Spf => "spf",
        }
    }
}

/// Why a message failed authentication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthFailure {
    /// No `Authentication-Results` header at all.
    NoResults,
    /// The topmost header was not written by the configured provider.
    Untrusted,
    /// Neither DKIM nor SPF passed.
    NotPassed,
    /// A check passed, but for a domain not aligned with From.
    NotAligned,
}

impl AuthFailure {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoResults => "AUTH_RESULTS_MISSING",
            Self::Untrusted => "AUTH_RESULTS_UNTRUSTED",
            Self::NotPassed => "AUTH_NOT_PASSED",
            Self::NotAligned => "AUTH_NOT_ALIGNED",
        }
    }
}

/// The authentication verdict for one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthOutcome {
    Pass { method: AuthMethod, domain: String },
    Fail(AuthFailure),
}

impl AuthOutcome {
    pub fn passed(&self) -> bool {
        matches!(self, Self::Pass { .. })
    }
}

/// Judge a message. `results` are the raw values of its
/// `Authentication-Results` headers, topmost first; `from_domain` is the
/// lowercased domain of its single From address.
pub fn evaluate(results: &[&str], authserv_id: &str, from_domain: &str) -> AuthOutcome {
    let Some(top) = results.first() else {
        return AuthOutcome::Fail(AuthFailure::NoResults);
    };
    let cleaned = strip_comments(top);
    let mut parts = split_unquoted(&cleaned, |c| c == ';').into_iter();
    let id = parts
        .next()
        .and_then(|head| head.split_whitespace().next().map(str::to_ascii_lowercase))
        .unwrap_or_default();
    if id.is_empty() || id != authserv_id.trim().to_ascii_lowercase() {
        return AuthOutcome::Fail(AuthFailure::Untrusted);
    }
    let mut passed_unaligned = false;
    for resinfo in parts {
        let Some(result) = parse_resinfo(&resinfo) else {
            continue;
        };
        if result.result != "pass" {
            continue;
        }
        let domain = match result.method.as_str() {
            "dkim" => result
                .prop("header.d")
                .filter(|d| !d.contains('@'))
                .or_else(|| result.prop("header.i").and_then(domain_of)),
            "spf" => result.prop("smtp.mailfrom").and_then(domain_of),
            _ => continue,
        };
        let Some(domain) = domain
            .map(|d| d.trim_end_matches('.').to_ascii_lowercase())
            .filter(|d| plain_domain(d))
        else {
            continue;
        };
        let method = if result.method == "dkim" {
            AuthMethod::Dkim
        } else {
            AuthMethod::Spf
        };
        if aligned(&domain, from_domain) {
            return AuthOutcome::Pass { method, domain };
        }
        passed_unaligned = true;
    }
    AuthOutcome::Fail(if passed_unaligned {
        AuthFailure::NotAligned
    } else {
        AuthFailure::NotPassed
    })
}

/// `authenticated` is aligned with `from` when they are the same domain or
/// `authenticated` is a parent of `from`; both need at least two labels.
pub fn aligned(authenticated: &str, from: &str) -> bool {
    let a = authenticated.trim_end_matches('.').to_ascii_lowercase();
    let f = from.trim_end_matches('.').to_ascii_lowercase();
    if !a.contains('.') || !f.contains('.') || a.starts_with('.') || f.starts_with('.') {
        return false;
    }
    f == a || f.ends_with(&format!(".{a}"))
}

/// The domain part of `user@domain` or `@domain`; a bare domain as itself.
/// Values are plain (a quoted value never reaches here), so the last `@` is
/// the separator.
fn domain_of(value: &str) -> Option<&str> {
    Some(value.rsplit_once('@').map(|(_, d)| d).unwrap_or(value)).filter(|d| !d.is_empty())
}

/// Letters, digits, hyphens and dots only, no empty label, at most 253 bytes.
fn plain_domain(domain: &str) -> bool {
    !domain.is_empty()
        && domain.len() <= 253
        && domain
            .split('.')
            .all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

struct ResInfo {
    method: String,
    result: String,
    props: Vec<(String, String)>,
}

impl ResInfo {
    fn prop(&self, name: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
    }
}

/// `method[/version]=result [reason=...] [ptype.property=value ...]`,
/// tokenised outside quoted strings. A value with a quote or a backslash in
/// it is dropped (it can hide a different domain than it shows).
fn parse_resinfo(raw: &str) -> Option<ResInfo> {
    let tokens = split_unquoted(raw, char::is_whitespace);
    let mut tokens = tokens.iter().filter(|t| !t.is_empty());
    let (method, result) = tokens.next()?.split_once('=')?;
    let method = method
        .split('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let result = result.to_ascii_lowercase();
    let props = tokens
        .filter_map(|t| t.split_once('='))
        .filter(|(_, v)| !v.contains(['"', '\\']))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
        .collect();
    Some(ResInfo {
        method,
        result,
        props,
    })
}

/// Drop RFC 5322 comments (nested parentheses), keeping quoted strings intact.
fn strip_comments(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    for ch in raw.chars() {
        if escaped {
            if depth == 0 {
                out.push(ch);
            }
            escaped = false;
            continue;
        }
        match ch {
            '\\' => {
                escaped = true;
                if depth == 0 {
                    out.push(ch);
                }
            }
            '"' if depth == 0 => {
                quoted = !quoted;
                out.push(ch);
            }
            '(' if !quoted => {
                depth += 1;
                out.push(' ');
            }
            ')' if !quoted && depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Split where `is_sep` holds outside quoted strings; a backslash inside a
/// quoted string escapes the next character (so `\"` never ends it).
fn split_unquoted(raw: &str, is_sep: impl Fn(char) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for ch in raw.chars() {
        if escaped {
            escaped = false;
            current.push(ch);
            continue;
        }
        match ch {
            '\\' if quoted => {
                escaped = true;
                current.push(ch);
            }
            '"' => {
                quoted = !quoted;
                current.push(ch);
            }
            _ if !quoted && is_sep(ch) => {
                out.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    out.push(current.trim().to_string());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "mx.example.net";

    fn pass(method: AuthMethod, domain: &str) -> AuthOutcome {
        AuthOutcome::Pass {
            method,
            domain: domain.into(),
        }
    }

    #[test]
    fn a_provider_header_with_aligned_dkim_passes() {
        let h = "mx.example.net; dkim=pass header.i=@vendor.com header.s=s1 header.b=AbC; \
                 spf=softfail (domain of x@other.org) smtp.mailfrom=x@other.org; \
                 dmarc=pass (p=NONE) header.from=vendor.com";
        assert_eq!(
            evaluate(&[h], ID, "vendor.com"),
            pass(AuthMethod::Dkim, "vendor.com")
        );
    }

    #[test]
    fn header_d_wins_over_header_i_and_a_parent_domain_aligns() {
        let h = "MX.Example.NET 1; dkim=pass header.d=vendor.com header.i=@x.vendor.com";
        assert_eq!(
            evaluate(&[h], ID, "billing.vendor.com"),
            pass(AuthMethod::Dkim, "vendor.com")
        );
    }

    #[test]
    fn an_aligned_spf_pass_is_enough() {
        let h =
            "mx.example.net;\r\n spf=pass (sender ok) smtp.mailfrom=bounce@Vendor.com; dkim=none";
        assert_eq!(
            evaluate(&[h], ID, "vendor.com"),
            pass(AuthMethod::Spf, "vendor.com")
        );
    }

    #[test]
    fn a_header_from_another_server_is_untrusted() {
        let forged = "mx.example.net.attacker.io; dkim=pass header.d=vendor.com";
        assert_eq!(
            evaluate(&[forged], ID, "vendor.com"),
            AuthOutcome::Fail(AuthFailure::Untrusted)
        );
        // A trusted header further down never rescues an untrusted top one.
        let trusted = "mx.example.net; dkim=pass header.d=vendor.com";
        assert_eq!(
            evaluate(&[forged, trusted], ID, "vendor.com"),
            AuthOutcome::Fail(AuthFailure::Untrusted)
        );
    }

    #[test]
    fn no_header_means_no_results() {
        assert_eq!(
            evaluate(&[], ID, "vendor.com"),
            AuthOutcome::Fail(AuthFailure::NoResults)
        );
    }

    #[test]
    fn a_pass_for_an_unrelated_or_child_domain_is_not_aligned() {
        let h =
            "mx.example.net; dkim=pass header.d=mailer.net; spf=pass smtp.mailfrom=a@x.vendor.com";
        assert_eq!(
            evaluate(&[h], ID, "vendor.com"),
            AuthOutcome::Fail(AuthFailure::NotAligned)
        );
    }

    #[test]
    fn failures_and_neutral_results_do_not_pass() {
        let h =
            "mx.example.net; dkim=fail header.d=vendor.com; spf=neutral smtp.mailfrom=vendor.com";
        assert_eq!(
            evaluate(&[h], ID, "vendor.com"),
            AuthOutcome::Fail(AuthFailure::NotPassed)
        );
    }

    #[test]
    fn a_pass_hidden_in_a_comment_or_quote_is_ignored() {
        let h = "mx.example.net; dkim=fail (dkim=pass header.d=vendor.com) header.d=vendor.com; \
                 spf=fail reason=\"spf=pass; smtp.mailfrom=vendor.com\" smtp.mailfrom=vendor.com";
        assert_eq!(
            evaluate(&[h], ID, "vendor.com"),
            AuthOutcome::Fail(AuthFailure::NotPassed)
        );
    }

    #[test]
    fn a_quoted_local_part_cannot_smuggle_another_domain() {
        // The envelope sender is `"billing@vendor.com x"@attacker.com`: its
        // domain is attacker.com, never vendor.com.
        let h = "mx.example.net; spf=pass smtp.mailfrom=\"billing@vendor.com x\"@attacker.com";
        assert_eq!(
            evaluate(&[h], ID, "vendor.com"),
            AuthOutcome::Fail(AuthFailure::NotPassed)
        );
        // The same through DKIM's `header.i` fallback, and a quoted `header.d`.
        let h = "mx.example.net; dkim=pass header.i=\"x@vendor.com y\"@attacker.com";
        assert_eq!(
            evaluate(&[h], ID, "vendor.com"),
            AuthOutcome::Fail(AuthFailure::NotPassed)
        );
        let h = "mx.example.net; dkim=pass header.d=\"vendor.com\"";
        assert_eq!(
            evaluate(&[h], ID, "vendor.com"),
            AuthOutcome::Fail(AuthFailure::NotPassed)
        );
        // An escaped quote does not end a quoted string early, so the pass
        // inside it is still not a resinfo.
        let h = "mx.example.net; spf=fail reason=\"a\\\" ; dkim=pass header.d=vendor.com ; b\"";
        assert_eq!(
            evaluate(&[h], ID, "vendor.com"),
            AuthOutcome::Fail(AuthFailure::NotPassed)
        );
        // A plain envelope sender in the same header still passes.
        let h = "mx.example.net; spf=pass smtp.mailfrom=billing@vendor.com";
        assert_eq!(
            evaluate(&[h], ID, "vendor.com"),
            pass(AuthMethod::Spf, "vendor.com")
        );
    }

    #[test]
    fn a_malformed_domain_never_passes() {
        for value in [
            "header.d=vendor.com@x",
            "header.d=vend_or.com",
            "header.d=vendor..com",
        ] {
            let h = format!("mx.example.net; dkim=pass {value}");
            assert!(
                !evaluate(&[h.as_str()], ID, "vendor.com").passed(),
                "{value}"
            );
        }
    }

    #[test]
    fn single_label_domains_never_align() {
        assert!(!aligned("com", "vendor.com"));
        assert!(!aligned("vendor.com", "com"));
        assert!(aligned("vendor.com", "vendor.com."));
        assert!(!aligned("evilvendor.com", "vendor.com"));
        assert!(!aligned("vendor.com", "evilvendor.com"));
    }
}
