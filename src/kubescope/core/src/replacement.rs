//! Which Pod took the place of one that was deleted or evicted, ported from
//! `kubescope.utils.replacement`.

use crate::pods::PodInfo;
use crate::quantity::age_seconds;

/// How long the replacement is waited for.
pub const WATCH_SECONDS: f64 = 180.0;
/// Between two looks at the Pods.
pub const POLL_SECONDS: f64 = 4.0;

fn stem(name: &str) -> &str {
    name.rsplit_once('-').map_or(name, |(head, _)| head)
}

fn siblings(gone: &PodInfo, pod: &PodInfo) -> bool {
    match &gone.owner {
        Some(owner) => pod.owner.as_ref() == Some(owner),
        None => stem(&pod.name) == stem(&gone.name),
    }
}

/// The Pod that runs and is ready in the place of `gone`, `waited` seconds after
/// it was deleted, or `None` while there is none.
pub fn replacement_for<'a>(
    gone: &PodInfo,
    pods: &'a [PodInfo],
    waited: f64,
) -> Option<&'a PodInfo> {
    pods.iter().find(|pod| {
        pod.namespace == gone.namespace
            && pod.phase == "Running"
            && pod.total != 0
            && pod.ready == pod.total
            && siblings(gone, pod)
            && (pod.name != gone.name || age_seconds(&pod.age) < waited)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pod(name: &str, owner: Option<&str>, ready: usize, age: &str) -> PodInfo {
        PodInfo {
            namespace: "shop".into(),
            name: name.into(),
            phase: "Running".into(),
            ready,
            total: 1,
            age: age.into(),
            containers: vec![],
            restarts: 0,
            cpu: None,
            memory: None,
            owner: owner.map(|o| ("ReplicaSet".to_string(), o.to_string())),
            init_containers: vec![],
            container_states: vec![],
            node: String::new(),
            qos: String::new(),
        }
    }

    #[test]
    fn another_ready_pod_of_the_same_owner_replaces_the_one_that_went() {
        let gone = pod("web-aaa", Some("web"), 1, "1h");
        let pods = [
            pod("web-aaa", Some("web"), 1, "1h"),
            pod("web-bbb", Some("web"), 0, "5s"),
            pod("web-ccc", Some("web"), 1, "5s"),
        ];
        assert_eq!(replacement_for(&gone, &pods, 10.0).unwrap().name, "web-ccc");
        assert!(replacement_for(&gone, &pods[..2], 10.0).is_none());
    }

    #[test]
    fn the_same_name_born_after_the_delete_is_the_replacement() {
        let gone = pod("db-0", Some("db"), 1, "2d");
        assert!(replacement_for(&gone, &[pod("db-0", Some("db"), 1, "2d")], 30.0).is_none());
        assert!(replacement_for(&gone, &[pod("db-0", Some("db"), 1, "9s")], 30.0).is_some());
    }

    #[test]
    fn without_an_owner_the_name_up_to_the_last_word_decides() {
        let gone = pod("job-x-1", None, 1, "1h");
        assert!(replacement_for(&gone, &[pod("job-x-2", None, 1, "1s")], 5.0).is_some());
        assert!(replacement_for(&gone, &[pod("job-y-2", None, 1, "1s")], 5.0).is_none());
    }
}
