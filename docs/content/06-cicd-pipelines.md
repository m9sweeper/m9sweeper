---
id: cicd-pipelines
order: 6
category: "Image Scanning"
title: "Scanning in CI/CD Pipelines"
summary: "Gate GitHub Actions, GitLab CI, and Jenkins builds with m9-trawler scan."
---

Run `m9-trawler scan` in your build pipeline:

```bash
m9-trawler scan \
  --url https://m9.example.com \
  --api-key "$M9_API_KEY" \
  --cluster-name prod \
  --image-url ghcr.io/org/app:sha
```

### Exit Codes

- `0` — Compliant with cluster policies
- `2` — Non-compliant (fail CI/CD build)
- `1` — Runtime or connectivity error
