---
id: sso-ldap
order: 19
category: "Single Sign-On"
title: "LDAP & Active Directory (14-Field Config)"
summary: "Pure-Rust ldap3 over rustls with strict group-overrides-default authority resolution."
---

Configure all 14 LDAP / Active Directory fields in Organization → SSO / LDAP (LDAP URL, User Search Base, Username Attribute, Default User Authority, Admin Bind DN/Password, Group Search Base, ObjectClass, Member Attr, Auth Attr, and View-Only / Admin / SuperAdmin group mappings).

Matched LDAP group authorities strictly override defaultUserAuthority even when lower. If no group matches and defaultUserAuthority is NONE, login is rejected with 403 Forbidden.
