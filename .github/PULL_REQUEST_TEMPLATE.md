## Summary

- What changed and why?

## Verification Checklist

- [ ] Rust checks pass: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] `cargo deny check` passes (no banned crates or OpenSSL reintroduced)
- [ ] Frontend checks pass (`frontend/package.json` `"dependencies": {}`, `npm run check`, `npm test`, `npm run build`)
- [ ] Docs compile cleanly (`node docs/build.mjs --check && node docs/build.mjs && node docs/build.mjs --site`)
- [ ] Helm & K8s schemas pass (`TIERS=unit bash tests/k8s-matrix/run-matrix.sh` + `trivy config` 0 misconfigurations)
- [ ] RBAC & Pod Security Standards (`restricted`) invariants preserved
