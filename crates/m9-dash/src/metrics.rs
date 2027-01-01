//! Zero-dependency Prometheus text exposition formatter preserving all 24 exact v1 metric names.

use std::fmt::Write;

use crate::db::{PgPool, Row};

use crate::error::AppResult;

/// Escapes Prometheus exposition label values (`\`, `"`, `\n`).
fn esc_label(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// Emits `# HELP` and `# TYPE <name> gauge` headers for a Prometheus metric family.
fn write_gauge_header(buf: &mut String, name: &str, help: &str) {
    let _ = writeln!(buf, "# HELP {name} {help}");
    let _ = writeln!(buf, "# TYPE {name} gauge");
}

/// Renders lightweight process & PostgreSQL `scan_jobs` queue depth gauges (`/api/v1/metrics`).
pub async fn render_process_metrics(pool: &PgPool) -> AppResult<String> {
    let queued: i64 =
        crate::db::query_scalar("SELECT COUNT(*) FROM scan_jobs WHERE status = 'queued'")
            .fetch_one(pool)
            .await
            .unwrap_or(0);
    let running: i64 =
        crate::db::query_scalar("SELECT COUNT(*) FROM scan_jobs WHERE status = 'running'")
            .fetch_one(pool)
            .await
            .unwrap_or(0);

    let mut out = String::with_capacity(512);
    write_gauge_header(
        &mut out,
        "m9_scan_jobs_queued",
        "Number of queued image scan jobs",
    );
    let _ = writeln!(out, "m9_scan_jobs_queued {queued}");
    write_gauge_header(
        &mut out,
        "m9_scan_jobs_running",
        "Number of running image scan jobs",
    );
    let _ = writeln!(out, "m9_scan_jobs_running {running}");
    Ok(out)
}

/// Renders all 24 exact v1 environment metrics for Grafana dashboard & PrometheusRule compatibility.
pub async fn render_environment_metrics(pool: &PgPool) -> AppResult<String> {
    let clusters =
        crate::db::query("SELECT id, name FROM clusters WHERE deleted_at IS NULL ORDER BY id")
            .fetch_all(pool)
            .await?;

    let mut out = String::with_capacity(4096);
    let cluster_gauges = [
        ("num_images_running", "Number of running images in cluster"),
        (
            "num_images_with_vulnerabilities",
            "Number of running images with vulnerabilities",
        ),
        ("total_cves", "Total CVEs across running images"),
        ("num_critical_cves", "Critical CVEs across running images"),
        ("num_fixable_critical_cves", "Fixable critical CVEs"),
        ("num_major_cves", "High/Major CVEs across running images"),
        ("num_fixable_major_cves", "Fixable high/major CVEs"),
        ("num_medium_cves", "Medium CVEs across running images"),
        ("num_fixable_medium_cves", "Fixable medium CVEs"),
        ("num_low_cves", "Low CVEs across running images"),
        ("num_fixable_low_cves", "Fixable low CVEs"),
        (
            "num_negligible_cves",
            "Negligible CVEs across running images",
        ),
        ("num_fixable_negligible_cves", "Fixable negligible CVEs"),
        ("kube_bench_passed_tests", "Latest kube-bench passed tests"),
        ("kube_bench_failed_tests", "Latest kube-bench failed tests"),
        (
            "kube_bench_tests_with_warnings",
            "Latest kube-bench warning tests",
        ),
        (
            "kube_bench_tests_with_info_alerts",
            "Latest kube-bench info tests",
        ),
        (
            "kube_hunter_num_low_vulnerabilities",
            "Latest cluster pentest low findings",
        ),
        (
            "kube_hunter_num_medium_vulnerabilities",
            "Latest cluster pentest medium findings",
        ),
        (
            "kube_hunter_num_high_vulnerabilities",
            "Latest cluster pentest high findings",
        ),
        (
            "kube_hunter_num_unknown_vulnerabilities",
            "Latest cluster pentest unknown findings",
        ),
    ];

    let mut series: std::collections::HashMap<&str, Vec<String>> = std::collections::HashMap::new();
    for (name, _) in &cluster_gauges {
        series.insert(*name, Vec::new());
    }

    let mut ns_compliant_lines = Vec::new();
    let mut ns_noncompliant_lines = Vec::new();
    let mut ns_pct_lines = Vec::new();

    for c in clusters {
        let cid: i64 = c.try_get("id")?;
        let cname: String = c.try_get("name")?;
        let lbl = esc_label(&cname);

        let img_row = crate::db::query(
            "SELECT
                COUNT(*)::BIGINT AS running,
                COUNT(*) FILTER (WHERE critical_issues + major_issues + medium_issues + low_issues + negligible_issues > 0)::BIGINT AS with_vulns,
                COALESCE(SUM(critical_issues), 0)::BIGINT AS crit,
                COALESCE(SUM(major_issues), 0)::BIGINT AS major,
                COALESCE(SUM(medium_issues), 0)::BIGINT AS med,
                COALESCE(SUM(low_issues), 0)::BIGINT AS low,
                COALESCE(SUM(negligible_issues), 0)::BIGINT AS neg
             FROM images WHERE cluster_id = $1 AND running_in_cluster = TRUE AND deleted_at IS NULL",
        )
        .bind(cid)
        .fetch_one(pool)
        .await?;

        let running: i64 = img_row.try_get("running")?;
        let with_vulns: i64 = img_row.try_get("with_vulns")?;
        let crit: i64 = img_row.try_get("crit")?;
        let major: i64 = img_row.try_get("major")?;
        let med: i64 = img_row.try_get("med")?;
        let low: i64 = img_row.try_get("low")?;
        let neg: i64 = img_row.try_get("neg")?;
        let total = crit + major + med + low + neg;

        if let Some(v) = series.get_mut("num_images_running") {
            v.push(format!("num_images_running{{cluster=\"{lbl}\"}} {running}"));
        }
        if let Some(v) = series.get_mut("num_images_with_vulnerabilities") {
            v.push(format!(
                "num_images_with_vulnerabilities{{cluster=\"{lbl}\"}} {with_vulns}"
            ));
        }
        if let Some(v) = series.get_mut("total_cves") {
            v.push(format!("total_cves{{cluster=\"{lbl}\"}} {total}"));
        }
        for (k, val) in [
            ("num_critical_cves", crit),
            ("num_fixable_critical_cves", 0),
            ("num_major_cves", major),
            ("num_fixable_major_cves", 0),
            ("num_medium_cves", med),
            ("num_fixable_medium_cves", 0),
            ("num_low_cves", low),
            ("num_fixable_low_cves", 0),
            ("num_negligible_cves", neg),
            ("num_fixable_negligible_cves", 0),
        ] {
            if let Some(v) = series.get_mut(k) {
                v.push(format!("{k}{{cluster=\"{lbl}\"}} {val}"));
            }
        }

        // Latest kube-bench summary
        let bench = crate::db::query(
            "SELECT results_summary FROM kube_bench WHERE cluster_id = $1 AND deleted_at IS NULL ORDER BY created_at DESC LIMIT 1",
        )
        .bind(cid)
        .fetch_optional(pool)
        .await?;
        let (bp, bf, bw, bi) = if let Some(b) = bench {
            let j: serde_json::Value = b.try_get("results_summary")?;
            (
                j.get("total_pass")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                j.get("total_fail")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                j.get("total_warn")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                j.get("total_info")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
            )
        } else {
            (0, 0, 0, 0)
        };
        for (k, val) in [
            ("kube_bench_passed_tests", bp),
            ("kube_bench_failed_tests", bf),
            ("kube_bench_tests_with_warnings", bw),
            ("kube_bench_tests_with_info_alerts", bi),
        ] {
            if let Some(v) = series.get_mut(k) {
                v.push(format!("{k}{{cluster=\"{lbl}\"}} {val}"));
            }
        }

        // Latest cluster pentest / kube-hunter counts
        let kh = crate::db::query(
            "SELECT vulnerabilities FROM kube_hunter WHERE cluster_id = $1 AND deleted_at IS NULL ORDER BY created_at DESC LIMIT 1",
        )
        .bind(cid)
        .fetch_optional(pool)
        .await?;
        let (mut kl, mut km, mut khigh, mut ku) = (0i64, 0i64, 0i64, 0i64);
        if let Some(row) = kh {
            let vulns: serde_json::Value = row.try_get("vulnerabilities")?;
            for item in vulns.as_array().into_iter().flatten() {
                match item
                    .get("severity")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                {
                    "low" => kl += 1,
                    "medium" => km += 1,
                    "high" | "critical" => khigh += 1,
                    _ => ku += 1,
                }
            }
        }
        for (k, val) in [
            ("kube_hunter_num_low_vulnerabilities", kl),
            ("kube_hunter_num_medium_vulnerabilities", km),
            ("kube_hunter_num_high_vulnerabilities", khigh),
            ("kube_hunter_num_unknown_vulnerabilities", ku),
        ] {
            if let Some(v) = series.get_mut(k) {
                v.push(format!("{k}{{cluster=\"{lbl}\"}} {val}"));
            }
        }

        // Per-namespace pod compliance gauges
        let pod_rows = crate::db::query(
            "SELECT namespace,
                    COUNT(*) FILTER (WHERE compliant = TRUE)::BIGINT AS ok,
                    COUNT(*) FILTER (WHERE compliant = FALSE)::BIGINT AS bad
             FROM kubernetes_pods WHERE cluster_id = $1 GROUP BY namespace",
        )
        .bind(cid)
        .fetch_all(pool)
        .await?;
        for pr in pod_rows {
            let ns: String = pr.try_get("namespace")?;
            let ok: i64 = pr.try_get("ok")?;
            let bad: i64 = pr.try_get("bad")?;
            let total_pods = ok + bad;
            let pct = if total_pods > 0 {
                (ok as f64 / total_pods as f64) * 100.0
            } else {
                100.0
            };
            let nsl = esc_label(&ns);
            ns_compliant_lines.push(format!(
                "num_pods_compliant{{namespace=\"{nsl}\",cluster=\"{lbl}\"}} {ok}"
            ));
            ns_noncompliant_lines.push(format!(
                "num_pods_noncompliant{{namespace=\"{nsl}\",cluster=\"{lbl}\"}} {bad}"
            ));
            ns_pct_lines.push(format!(
                "current_pod_compliance_percentage{{namespace=\"{nsl}\",cluster=\"{lbl}\"}} {pct:.2}"
            ));
        }
    }

    for (name, help) in &cluster_gauges {
        write_gauge_header(&mut out, name, help);
        if let Some(lines) = series.get(name) {
            for l in lines {
                let _ = writeln!(out, "{l}");
            }
        }
    }

    write_gauge_header(
        &mut out,
        "num_pods_compliant",
        "Compliant pods per namespace",
    );
    for l in ns_compliant_lines {
        let _ = writeln!(out, "{l}");
    }
    write_gauge_header(
        &mut out,
        "num_pods_noncompliant",
        "Non-compliant pods per namespace",
    );
    for l in ns_noncompliant_lines {
        let _ = writeln!(out, "{l}");
    }
    write_gauge_header(
        &mut out,
        "current_pod_compliance_percentage",
        "Pod compliance percentage per namespace",
    );
    for l in ns_pct_lines {
        let _ = writeln!(out, "{l}");
    }

    Ok(out)
}
