//! Native pure-Rust Kubesec-compatible Kubernetes manifest scoring engine.
//! Eliminates the external Kubesec Go sidecar container completely.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KubesecItem {
    pub id: String,
    pub selector: String,
    pub reason: String,
    pub points: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KubesecScoring {
    pub critical: Vec<KubesecItem>,
    pub advise: Vec<KubesecItem>,
    pub passed: Vec<KubesecItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KubesecScanResult {
    pub object: String,
    pub valid: bool,
    pub file_name: String,
    pub score: i32,
    pub scoring: KubesecScoring,
}

/// Scores one or more YAML/JSON Kubernetes manifests (supports multi-document `---` YAML).
pub fn score_manifest(raw_yaml_or_json: &str, file_name: &str) -> Vec<KubesecScanResult> {
    let mut results = Vec::new();
    for doc in serde_yaml_ng::Deserializer::from_str(raw_yaml_or_json) {
        let value: Result<Value, _> = Deserialize::deserialize(doc);
        match value {
            Ok(Value::Null) => continue,
            Ok(v) => results.push(score_k8s_object(&v, file_name)),
            Err(err) => results.push(KubesecScanResult {
                object: "Invalid/Manifest".to_string(),
                valid: false,
                file_name: file_name.to_string(),
                score: 0,
                scoring: KubesecScoring {
                    critical: vec![KubesecItem {
                        id: "InvalidYAML".to_string(),
                        selector: ".".to_string(),
                        reason: format!("Failed to parse manifest: {err}"),
                        points: 0,
                    }],
                    ..Default::default()
                },
            }),
        }
    }
    if results.is_empty() {
        results.push(KubesecScanResult {
            object: "Empty/Manifest".to_string(),
            valid: false,
            file_name: file_name.to_string(),
            score: 0,
            scoring: KubesecScoring::default(),
        });
    }
    results
}

/// Scores a single Kubernetes Pod / Deployment / DaemonSet / StatefulSet / ReplicaSet / Job / CronJob JSON object.
pub fn score_k8s_object(obj: &Value, file_name: &str) -> KubesecScanResult {
    let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("Unknown");
    let name = obj
        .pointer("/metadata/name")
        .and_then(Value::as_str)
        .unwrap_or("unnamed");
    let namespace = obj
        .pointer("/metadata/namespace")
        .and_then(Value::as_str)
        .unwrap_or("default");

    let pod_spec = match kind {
        "Pod" => obj.get("spec"),
        "Deployment" | "DaemonSet" | "StatefulSet" | "ReplicaSet" | "Job" => {
            obj.pointer("/spec/template/spec")
        }
        "CronJob" => obj.pointer("/spec/jobTemplate/spec/template/spec"),
        _ => None,
    };

    let Some(spec) = pod_spec else {
        return KubesecScanResult {
            object: format!("{kind}/{name}.{namespace}"),
            valid: false,
            file_name: file_name.to_string(),
            score: 0,
            scoring: KubesecScoring::default(),
        };
    };

    let mut scoring = KubesecScoring::default();
    let mut score: i32 = 0;

    // Pod-level checks
    if spec.get("hostNetwork").and_then(Value::as_bool) == Some(true) {
        score -= 9;
        scoring.critical.push(KubesecItem {
            id: "HostNetwork".into(),
            selector: ".spec.hostNetwork == true".into(),
            reason: "Sharing the host's network namespace permits processes in the pod to communicate with processes bound to the host's loopback adapter".into(),
            points: -9,
        });
    }
    if spec.get("hostPID").and_then(Value::as_bool) == Some(true) {
        score -= 9;
        scoring.critical.push(KubesecItem {
            id: "HostPID".into(),
            selector: ".spec.hostPID == true".into(),
            reason: "Sharing the host's PID namespace allows visibility of processes on the host"
                .into(),
            points: -9,
        });
    }
    if spec.get("hostIPC").and_then(Value::as_bool) == Some(true) {
        score -= 9;
        scoring.critical.push(KubesecItem {
            id: "HostIPC".into(),
            selector: ".spec.hostIPC == true".into(),
            reason: "Sharing the host's IPC namespace allows inter-process communication with host processes".into(),
            points: -9,
        });
    }

    // Check mounted container runtime sockets
    if let Some(volumes) = spec.get("volumes").and_then(Value::as_array) {
        for vol in volumes {
            if let Some(path) = vol.pointer("/hostPath/path").and_then(Value::as_str)
                && (path.contains("docker.sock")
                    || path.contains("containerd.sock")
                    || path.contains("crio.sock"))
            {
                score -= 9;
                scoring.critical.push(KubesecItem {
                    id: "DockerSocketMounted".into(),
                    selector: format!(".spec.volumes[].hostPath.path == \"{path}\""),
                    reason: "Mounting the container runtime socket grants root-equivalent access to the node".into(),
                    points: -9,
                });
            }
        }
    }

    // ServiceAccount checks
    if spec
        .get("automountServiceAccountToken")
        .and_then(Value::as_bool)
        == Some(false)
    {
        score += 1;
        scoring.passed.push(KubesecItem {
            id: "ServiceAccountNoAutoMount".into(),
            selector: ".spec.automountServiceAccountToken == false".into(),
            reason: "Service account token is not automatically mounted".into(),
            points: 1,
        });
    } else {
        scoring.advise.push(KubesecItem {
            id: "ServiceAccountNoAutoMount".into(),
            selector: ".spec.automountServiceAccountToken == false".into(),
            reason: "Disable automountServiceAccountToken if the pod does not need Kubernetes API access".into(),
            points: 1,
        });
    }

    let pod_seccomp = spec
        .pointer("/securityContext/seccompProfile/type")
        .and_then(Value::as_str)
        .is_some_and(|t| t == "RuntimeDefault" || t == "Localhost");

    let pod_run_as_non_root = spec
        .pointer("/securityContext/runAsNonRoot")
        .and_then(Value::as_bool)
        == Some(true);

    // Container-level checks (containers + initContainers)
    let containers = spec
        .get("containers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .chain(
            spec.get("initContainers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        );

    for c in containers {
        let cname = c.get("name").and_then(Value::as_str).unwrap_or("container");
        let sc = c.get("securityContext");

        if sc
            .and_then(|s| s.get("privileged"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            score -= 30;
            scoring.critical.push(KubesecItem {
                id: "Privileged".into(),
                selector: format!("containers[{cname}].securityContext.privileged == true"),
                reason: "Privileged containers can disable nearly all host isolation".into(),
                points: -30,
            });
        }

        if sc
            .and_then(|s| s.get("allowPrivilegeEscalation"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            score -= 7;
            scoring.critical.push(KubesecItem {
                id: "AllowPrivilegeEscalation".into(),
                selector: format!("containers[{cname}].securityContext.allowPrivilegeEscalation == true"),
                reason: "Allowing privilege escalation lets child processes gain more privileges than their parent".into(),
                points: -7,
            });
        }

        // Capabilities
        if let Some(adds) = sc
            .and_then(|s| s.pointer("/capabilities/add"))
            .and_then(Value::as_array)
        {
            for cap in adds.iter().filter_map(Value::as_str) {
                if cap.eq_ignore_ascii_case("SYS_ADMIN") {
                    score -= 30;
                    scoring.critical.push(KubesecItem {
                        id: "CapSysAdmin".into(),
                        selector: format!("containers[{cname}].securityContext.capabilities.add"),
                        reason: "CAP_SYS_ADMIN is nearly equivalent to running privileged".into(),
                        points: -30,
                    });
                } else if cap.eq_ignore_ascii_case("ALL") {
                    score -= 10;
                    scoring.critical.push(KubesecItem {
                        id: "CapAll".into(),
                        selector: format!("containers[{cname}].securityContext.capabilities.add"),
                        reason:
                            "Adding ALL Linux capabilities grants unnecessary kernel privileges"
                                .into(),
                        points: -10,
                    });
                }
            }
        }

        let drops_all = sc
            .and_then(|s| s.pointer("/capabilities/drop"))
            .and_then(Value::as_array)
            .is_some_and(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .any(|s| s.eq_ignore_ascii_case("ALL"))
            });
        if drops_all {
            score += 1;
            scoring.passed.push(KubesecItem {
                id: "DropCapAll".into(),
                selector: format!("containers[{cname}].securityContext.capabilities.drop"),
                reason: "All Linux capabilities are dropped".into(),
                points: 1,
            });
        } else {
            scoring.advise.push(KubesecItem {
                id: "DropCapAll".into(),
                selector: format!("containers[{cname}].securityContext.capabilities.drop"),
                reason: "Drop ALL capabilities and add back only what is strictly required".into(),
                points: 1,
            });
        }

        let run_as_non_root = pod_run_as_non_root
            || sc
                .and_then(|s| s.get("runAsNonRoot"))
                .and_then(Value::as_bool)
                == Some(true);
        if run_as_non_root {
            score += 1;
            scoring.passed.push(KubesecItem {
                id: "RunAsNonRoot".into(),
                selector: format!("containers[{cname}].securityContext.runAsNonRoot == true"),
                reason: "Force the running image to run as a non-root user".into(),
                points: 1,
            });
        } else {
            scoring.advise.push(KubesecItem {
                id: "RunAsNonRoot".into(),
                selector: format!("containers[{cname}].securityContext.runAsNonRoot == true"),
                reason: "Set runAsNonRoot: true to prevent root execution".into(),
                points: 1,
            });
        }

        if sc
            .and_then(|s| s.get("readOnlyRootFilesystem"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            score += 1;
            scoring.passed.push(KubesecItem {
                id: "ReadOnlyRootFilesystem".into(),
                selector: format!("containers[{cname}].securityContext.readOnlyRootFilesystem == true"),
                reason: "An immutable root filesystem prevents attackers from writing binaries or scripts".into(),
                points: 1,
            });
        } else {
            scoring.advise.push(KubesecItem {
                id: "ReadOnlyRootFilesystem".into(),
                selector: format!(
                    "containers[{cname}].securityContext.readOnlyRootFilesystem == true"
                ),
                reason: "Enable readOnlyRootFilesystem: true and mount emptyDir for writable paths"
                    .into(),
                points: 1,
            });
        }

        let has_seccomp = pod_seccomp
            || sc
                .and_then(|s| s.pointer("/seccompProfile/type"))
                .and_then(Value::as_str)
                .is_some_and(|t| t == "RuntimeDefault" || t == "Localhost");
        if has_seccomp {
            score += 1;
            scoring.passed.push(KubesecItem {
                id: "SeccompProfile".into(),
                selector: format!("containers[{cname}].securityContext.seccompProfile.type"),
                reason: "Seccomp profile restricts available Linux syscalls".into(),
                points: 1,
            });
        } else {
            scoring.advise.push(KubesecItem {
                id: "SeccompProfile".into(),
                selector: format!("containers[{cname}].securityContext.seccompProfile.type"),
                reason: "Configure seccompProfile.type: RuntimeDefault".into(),
                points: 1,
            });
        }

        let has_limits = c.pointer("/resources/limits/cpu").is_some()
            && c.pointer("/resources/limits/memory").is_some();
        if has_limits {
            score += 1;
            scoring.passed.push(KubesecItem {
                id: "ResourceLimits".into(),
                selector: format!("containers[{cname}].resources.limits"),
                reason: "CPU and memory limits protect cluster stability".into(),
                points: 1,
            });
        } else {
            scoring.advise.push(KubesecItem {
                id: "ResourceLimits".into(),
                selector: format!("containers[{cname}].resources.limits"),
                reason: "Set explicit CPU and memory resource limits".into(),
                points: 1,
            });
        }
    }

    KubesecScanResult {
        object: format!("{kind}/{name}.{namespace}"),
        valid: true,
        file_name: file_name.to_string(),
        score,
        scoring,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privileged_pod_scores_strongly_negative() {
        let yaml = r#"
apiVersion: v1
kind: Pod
metadata:
  name: bad-pod
  namespace: default
spec:
  hostNetwork: true
  containers:
    - name: app
      image: nginx:latest
      securityContext:
        privileged: true
"#;
        let res = score_manifest(yaml, "bad.yaml");
        assert_eq!(res.len(), 1);
        assert!(res[0].valid);
        assert!(res[0].score <= -39);
        assert!(res[0].scoring.critical.iter().any(|i| i.id == "Privileged"));
        assert!(
            res[0]
                .scoring
                .critical
                .iter()
                .any(|i| i.id == "HostNetwork")
        );
    }

    #[test]
    fn hardened_pss_restricted_deployment_scores_positive() {
        let yaml = r#"
apiVersion: apps/v1
kind: Deployment
metadata:
  name: m9-dash
  namespace: m9sweeper-system
spec:
  template:
    spec:
      automountServiceAccountToken: false
      securityContext:
        runAsNonRoot: true
        seccompProfile:
          type: RuntimeDefault
      containers:
        - name: dash
          image: ghcr.io/m9sweeper/dash:2.0.0
          securityContext:
            allowPrivilegeEscalation: false
            readOnlyRootFilesystem: true
            capabilities:
              drop: ["ALL"]
          resources:
            limits:
              cpu: "500m"
              memory: "128Mi"
"#;
        let res = score_manifest(yaml, "dash.yaml");
        assert_eq!(res.len(), 1);
        assert!(res[0].valid);
        assert!(res[0].score >= 6);
        assert!(res[0].scoring.critical.is_empty());
    }
}
