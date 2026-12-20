//! Join tokens require a cluster CA hash: `K10<ca-hash>::<credentials>`.

use crate::PlanError;

/// The credentials of a join token with a CA hash.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct JoinToken<'a> {
    credentials: &'a str,
}

impl std::fmt::Debug for JoinToken<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinToken").finish_non_exhaustive()
    }
}

impl<'a> JoinToken<'a> {
    /// Check the token format. K3s or RKE2 verifies the hash against the cluster CA.
    ///
    /// # Errors
    ///
    /// When the token lacks a 64-digit hexadecimal CA hash or credentials.
    pub fn parse(text: &'a str) -> Result<Self, PlanError> {
        let Some((hash, credentials)) = text
            .trim()
            .strip_prefix("K10")
            .and_then(|rest| rest.split_once("::"))
        else {
            return Err(PlanError::MissingCaHash);
        };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(PlanError::MissingCaHash);
        }
        if credentials.is_empty() || credentials.chars().any(char::is_whitespace) {
            return Err(PlanError::Config(
                "join token: invalid credentials".to_owned(),
            ));
        }
        Ok(Self { credentials })
    }

    /// The id of a bootstrap token, `[a-z0-9]{6}.[a-z0-9]{16}`, which `token delete` takes.
    #[must_use]
    pub fn bootstrap_id(&self) -> Option<&'a str> {
        let ok = |s: &str, n: usize| {
            s.len() == n
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        };
        self.credentials
            .split_once('.')
            .filter(|(id, secret)| ok(id, 6) && ok(secret, 16))
            .map(|(id, _)| id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "2c2a4a3f5e0e5e7f3c1b1d9a8f7e6d5c4b3a29181716151413121110090807aa";

    #[test]
    fn a_bootstrap_token_requires_the_cluster_ca_hash() {
        let text = format!(" K10{HASH}::abcdef.0123456789abcdef\n");
        assert_eq!(
            JoinToken::parse(&text).unwrap().bootstrap_id(),
            Some("abcdef")
        );
        for short in [
            "abcdef.0123456789abcdef",
            "server:secret",
            "K10::server:secret",
            "K10::abcdef.0123456789abcdef",
        ] {
            assert!(matches!(
                JoinToken::parse(short),
                Err(PlanError::MissingCaHash)
            ));
        }
    }

    #[test]
    fn a_server_token_is_no_bootstrap_token() {
        let text = format!("K10{HASH}::server:s3cret");
        let token = JoinToken::parse(&text).unwrap();
        assert_eq!(token.bootstrap_id(), None);
    }

    #[test]
    fn a_malformed_token_is_refused() {
        for bad in [
            format!("K10{HASH}::"),
            format!("K10{HASH}::a b"),
            format!("K10{HASH}0::server:x"),
            format!("K10{}::server:x", "z".repeat(64)),
        ] {
            assert!(JoinToken::parse(&bad).is_err());
        }
        for bad in ["K10abc::abcdef.0123456789abcdef", "K10", "K10::", "", "a b"] {
            assert!(JoinToken::parse(bad).is_err(), "{bad}");
        }
    }
}
