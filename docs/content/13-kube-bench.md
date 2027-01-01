---
id: kube-bench
order: 13
category: "Security Tools"
title: "CIS Benchmarks (kube-bench)"
summary: "Ingest and track CIS Kubernetes Benchmark v0.17+ reports for EKS, AKS, GKE, ACK, Master, and Node."
---

POST /api/kube-bench/{clusterId} (authenticated with a KUBE_BENCH or SUPER_ADMIN API key) parses both legacy array and { Controls, Totals } v0.17+ JSON payloads, persists results in kube_bench, and updates Prometheus CIS gauges.
