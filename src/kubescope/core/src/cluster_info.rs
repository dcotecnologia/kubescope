//! What Amazon EKS says about the cluster itself: the two cards under the overview
//! (Cluster info and Networking). Ported from `get_cluster_info` of the original.

use kube::config::Kubeconfig;
use serde_json::Value;

use crate::login;

const NO_VALUE: &str = "—";

/// What the cloud provider says about the cluster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterInfo {
    pub status: String,
    pub version: String,
    pub platform_version: String,
    pub created: String,
    pub provider: String,
    pub endpoint: String,
    pub arn: String,
    pub role_arn: String,
    pub oidc_issuer: String,
    pub vpc_id: String,
    pub subnets: Vec<String>,
    pub security_group: String,
    pub additional_security_groups: Vec<String>,
    pub ip_family: String,
    pub service_cidr: String,
    pub endpoint_access: String,
    pub public_access_cidrs: Vec<String>,
}

/// The name, region and profile of the EKS cluster of a context, as its sign-in program
/// names them; `None` when the context is not an EKS one.
pub fn eks_target(config: &Kubeconfig, context: &str) -> Option<(String, String, String)> {
    let exec = login::sign_in_program(config, context)?;
    let (uses_aws, profile) = login::aws_profile(Some(&exec));
    let arguments = exec.args.clone().unwrap_or_default();
    let name = login::flag(&arguments, "--cluster-name")?;
    if !uses_aws {
        return None;
    }
    let region = login::flag(&arguments, "--region").unwrap_or_default();
    Some((name, region, profile.unwrap_or_default()))
}

fn text(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map_or_else(|| NO_VALUE.to_string(), str::to_string)
}

fn list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(|i| i.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase()
    })
}

/// The cards of an answer of `aws eks describe-cluster`.
pub fn parse(answer: &Value) -> ClusterInfo {
    let cluster = answer.get("cluster").unwrap_or(&Value::Null);
    let vpc = cluster.get("resourcesVpcConfig").unwrap_or(&Value::Null);
    let network = cluster.get("kubernetesNetworkConfig").unwrap_or(&Value::Null);
    let created = cluster
        .get("createdAt")
        .and_then(Value::as_str)
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .or_else(|| {
            // the CLI may give the time as seconds since 1970
            cluster
                .get("createdAt")
                .and_then(Value::as_f64)
                .and_then(|s| chrono::DateTime::from_timestamp(s as i64, 0))
                .map(|t| t.fixed_offset())
        })
        .map_or_else(|| NO_VALUE.to_string(), |t| t.format("%Y-%m-%d %H:%M").to_string());
    let access = match (
        vpc.get("endpointPublicAccess").and_then(Value::as_bool),
        vpc.get("endpointPrivateAccess").and_then(Value::as_bool),
    ) {
        (Some(true), Some(false)) => "Public",
        (Some(false), Some(true)) => "Private",
        (Some(true), Some(true)) => "Public and private",
        _ => NO_VALUE,
    };
    let status = cluster.get("status").and_then(Value::as_str).map_or_else(
        || NO_VALUE.to_string(),
        capitalize,
    );
    ClusterInfo {
        status,
        version: text(cluster.get("version")),
        platform_version: text(cluster.get("platformVersion")),
        created,
        provider: "EKS".into(),
        endpoint: text(cluster.get("endpoint")),
        arn: text(cluster.get("arn")),
        role_arn: text(cluster.get("roleArn")),
        oidc_issuer: text(cluster.pointer("/identity/oidc/issuer")),
        vpc_id: text(vpc.get("vpcId")),
        subnets: list(vpc.get("subnetIds")),
        security_group: text(vpc.get("clusterSecurityGroupId")),
        additional_security_groups: list(vpc.get("securityGroupIds")),
        ip_family: text(network.get("ipFamily")).replace("ipv", "IPv"),
        service_cidr: text(network.get("serviceIpv4Cidr")),
        endpoint_access: access.to_string(),
        public_access_cidrs: list(vpc.get("publicAccessCidrs")),
    }
}

/// The cells of the two cards: (title, value, columns taken of four).
pub type Cells = Vec<(String, String, i32)>;

/// The cells of the Cluster info card and of the Networking card.
pub fn cells(info: &ClusterInfo) -> (Cells, Cells) {
    let one = |title: &str, value: &str| (title.to_string(), value.to_string(), 1);
    let wide = |title: &str, value: &str| (title.to_string(), value.to_string(), 4);
    let or_dash = |items: &[String], separator: &str| {
        if items.is_empty() {
            NO_VALUE.to_string()
        } else {
            items.join(separator)
        }
    };
    let cluster = vec![
        one("Status", &info.status),
        one("Kubernetes version", &info.version),
        one("Platform version", &info.platform_version),
        one("Created", &info.created),
        one("Provider", &info.provider),
        wide("API server endpoint", &info.endpoint),
        wide("Cluster ARN", &info.arn),
        wide("Cluster IAM role ARN", &info.role_arn),
        wide("OpenID Connect provider URL", &info.oidc_issuer),
    ];
    let additional = if info.additional_security_groups.is_empty() {
        "None".to_string()
    } else {
        info.additional_security_groups.join(", ")
    };
    let networking = vec![
        one("VPC", &info.vpc_id),
        one("Cluster security group", &info.security_group),
        one("Additional security groups", &additional),
        one("API server endpoint access", &info.endpoint_access),
        one("Cluster IP address family", &info.ip_family),
        one("Service IPv4 range", &info.service_cidr),
        one("Public access source allowlist", &or_dash(&info.public_access_cidrs, ", ")),
        one("Subnets", &or_dash(&info.subnets, "\n")),
    ];
    (cluster, networking)
}

/// The arguments of the AWS CLI that read the cluster.
pub fn command(name: &str, region: &str, profile: &str) -> Vec<String> {
    let mut line: Vec<String> = ["aws", "eks", "describe-cluster", "--name", name]
        .iter()
        .map(|w| (*w).to_string())
        .collect();
    if !region.is_empty() {
        line.extend(["--region".to_string(), region.to_string()]);
    }
    if !profile.is_empty() {
        line.extend(["--profile".to_string(), profile.to_string()]);
    }
    line.extend(["--output".to_string(), "json".to_string()]);
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer() -> Value {
        json!({"cluster": {
            "status": "ACTIVE", "version": "1.37", "platformVersion": "eks.9",
            "createdAt": "2025-11-18T17:48:00+00:00",
            "endpoint": "https://x", "arn": "arn:aws:eks:us-east-1:1:cluster/p",
            "roleArn": "arn:aws:iam::1:role/r",
            "identity": {"oidc": {"issuer": "https://oidc"}},
            "resourcesVpcConfig": {"vpcId": "vpc-1", "subnetIds": ["s1", "s2"],
                "clusterSecurityGroupId": "sg-1", "securityGroupIds": [],
                "endpointPublicAccess": true, "endpointPrivateAccess": true,
                "publicAccessCidrs": ["0.0.0.0/0"]},
            "kubernetesNetworkConfig": {"ipFamily": "ipv4", "serviceIpv4Cidr": "172.20.0.0/16"}
        }})
    }

    #[test]
    fn the_answer_of_the_cli_becomes_the_cards() {
        let info = parse(&answer());
        assert_eq!(info.status, "Active");
        assert_eq!(info.created, "2025-11-18 17:48");
        assert_eq!(info.ip_family, "IPv4");
        assert_eq!(info.endpoint_access, "Public and private");
        let (cluster, networking) = cells(&info);
        assert_eq!(cluster.len(), 9);
        assert_eq!(cluster[5].2, 4);
        assert_eq!(networking[2].1, "None");
        assert_eq!(networking[7].1, "s1\ns2");
    }

    #[test]
    fn a_missing_field_shows_a_dash() {
        let info = parse(&json!({}));
        assert_eq!(info.version, "—");
        assert_eq!(info.created, "—");
        assert_eq!(info.endpoint_access, "—");
    }

    #[test]
    fn the_command_names_the_cluster_region_and_profile() {
        let line = command("prod", "us-east-1", "dev");
        assert_eq!(&line[..5], ["aws", "eks", "describe-cluster", "--name", "prod"]);
        assert!(line.windows(2).any(|w| w == ["--profile", "dev"]));
    }
}
