---
id: sso-oauth2
order: 18
category: "Single Sign-On"
title: "OAuth2 / OIDC (Google, Entra ID, Generic)"
summary: "PKCE S256 login flow with allowedUserDomains enforcement and READ_ONLY auto-provisioning."
---

Configure OAuth2 / OIDC providers in Organization → SSO / LDAP with Client ID, Client Secret, Authorization URI, Access Token URI, Scopes, and Allowed Domains.

Client secrets are encrypted at rest with XChaCha20-Poly1305 and redacted on read ("********"). Existing secrets are preserved automatically when editing non-secret fields.
