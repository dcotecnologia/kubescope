//! The global search, ported from `kubescope.cluster.search_resources`.

use crate::ClusterError;
use crate::client::Clusters;
use crate::overview::{items, text};

/// The kinds the search looks in.
const SEARCHED: [&str; 11] = [
    "Deployment",
    "StatefulSet",
    "DaemonSet",
    "ReplicaSet",
    "ReplicationController",
    "Job",
    "CronJob",
    "Service",
    "Ingress",
    "ConfigMap",
    "Pod",
];
const SEARCHED_CLUSTER_WIDE: [&str; 2] = ["Node", "Namespace"];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SearchHit {
    pub kind: String,
    /// Empty for the kinds that belong to the whole cluster.
    pub namespace: String,
    pub name: String,
}

impl Clusters {
    /// The name of the main resources of every namespace, for the global
    /// search, sorted by name, then kind, then namespace. A kind the person may
    /// not list is left out instead of failing it all.
    pub async fn search_resources(&self, context: &str) -> Result<Vec<SearchHit>, ClusterError> {
        let kinds = SEARCHED.iter().chain(SEARCHED_CLUSTER_WIDE.iter());
        let lists = futures_util::future::join_all(kinds.map(|kind| async move {
            let document = self.list_kind(context, kind, None, None).await.ok()?;
            let hits: Vec<SearchHit> = items(Some(&document))
                .iter()
                .filter_map(|item| {
                    let name = text(item, "/metadata/name").filter(|n| !n.is_empty())?;
                    let namespace = if SEARCHED_CLUSTER_WIDE.contains(kind) {
                        ""
                    } else {
                        text(item, "/metadata/namespace").unwrap_or("")
                    };
                    Some(SearchHit {
                        kind: kind.to_string(),
                        namespace: namespace.into(),
                        name: name.into(),
                    })
                })
                .collect();
            Some(hits)
        }))
        .await;
        let mut hits: Vec<SearchHit> = lists.into_iter().flatten().flatten().collect();
        hits.sort_by(|a, b| {
            (&a.name, &a.kind, &a.namespace).cmp(&(&b.name, &b.kind, &b.namespace))
        });
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use crate::client::tests::clusters;
    use crate::logs::tests::server;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    #[tokio::test]
    async fn a_kind_the_person_cannot_list_is_left_out() {
        let denied = r#"{"kind":"Status","status":"Failure","code":403,"reason":"Forbidden","message":"forbidden"}"#;
        let (url, _) = server(vec![
            (
                "/api/v1/pods",
                200,
                r#"{"items":[{"metadata":{"name":"web","namespace":"a"}}]}"#,
            ),
            (
                "/api/v1/nodes",
                200,
                r#"{"items":[{"metadata":{"name":"web","namespace":"ignored"}}]}"#,
            ),
            (
                "/deployments",
                200,
                r#"{"items":[{"metadata":{"name":"web","namespace":"b"}},{"metadata":{}}]}"#,
            ),
            ("/api/v1/services", 403, denied),
        ])
        .await;
        let c = clusters(url, Arc::new(AtomicUsize::new(0)));
        let hits = c.search_resources("c").await.unwrap();
        let rows: Vec<String> = hits
            .iter()
            .map(|h| format!("{}|{}|{}", h.name, h.kind, h.namespace))
            .collect();
        assert_eq!(rows, ["web|Deployment|b", "web|Node|", "web|Pod|a"]);
    }
}
