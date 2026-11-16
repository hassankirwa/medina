# Test-only JWT keys

Synthetic RSA keys used by `tests/e2e` to sign access tokens that the real verifier
(`medina_infrastructure::oidc::JwtVerifier`) checks. They protect nothing and must never be
configured in any running environment.

- `TEST_ONLY_rs256_private.pem` / `TEST_ONLY_rs256_public.pem`: the trusted test key (kid `test-key-1`).
- `TEST_ONLY_untrusted_private.pem`: an attacker's key, used to prove forged tokens are rejected.
