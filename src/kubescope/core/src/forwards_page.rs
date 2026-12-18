//! The Forwards page: the port forwards that are kept, as the rows of a table.

use crate::forwards::{self, Forward};

/// The columns of the table, in order.
pub const COLUMNS: [&str; 6] = ["#", "TITLE", "LOCAL", "TARGET", "STATUS", "DETAIL"];

/// The cells of the rows, in the order of the columns.
pub fn rows(items: &[Forward]) -> Vec<String> {
    items
        .iter()
        .flat_map(|item| {
            [
                item.number.to_string(),
                item.title.clone(),
                if item.local > 0 {
                    item.local.to_string()
                } else {
                    String::new()
                },
                item.target.clone(),
                item.status.clone(),
                item.detail.clone(),
            ]
        })
        .collect()
}

/// Stop the forward with this number: its program is asked to end and it is kept as
/// stopped. `false` when there is none.
pub fn stop(items: &mut [Forward], number: i64) -> bool {
    let Some(item) = items.iter_mut().find(|item| item.number == number) else {
        return false;
    };
    if item.active() && item.pid > 0 {
        forwards::terminate(item.pid);
    }
    item.status = forwards::STOPPED.to_string();
    true
}

/// Stop every forward that is running.
pub fn stop_all(items: &mut [Forward]) {
    let numbers: Vec<i64> = items.iter().map(|item| item.number).collect();
    for number in numbers {
        stop(items, number);
    }
}

/// Take away the forwards that are not running.
pub fn clear(items: &mut Vec<Forward>) {
    items.retain(Forward::active);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(number: i64, status: &str) -> Forward {
        let mut forward = Forward::new(number, "Service api", "kubectl", &["kubectl"]);
        forward.status = status.to_string();
        forward.local = 8080;
        forward.target = "api:80".into();
        forward
    }

    #[test]
    fn a_row_has_a_cell_for_each_column() {
        let cells = rows(&[item(1, forwards::RUNNING), item(2, forwards::STOPPED)]);
        assert_eq!(cells.len(), 2 * COLUMNS.len());
        assert_eq!(&cells[..4], ["1", "Service api", "8080", "api:80"]);
    }

    #[test]
    fn stopping_marks_the_forward_stopped() {
        let mut items = vec![item(1, forwards::RUNNING)];
        assert!(stop(&mut items, 1));
        assert_eq!(items[0].status, forwards::STOPPED);
        assert!(!stop(&mut items, 9));
    }

    #[test]
    fn clearing_keeps_only_the_running_ones() {
        let mut items = vec![item(1, forwards::RUNNING), item(2, forwards::FAILED)];
        clear(&mut items);
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn stopping_all_stops_each() {
        let mut items = vec![item(1, forwards::RUNNING), item(2, forwards::STARTING)];
        stop_all(&mut items);
        assert!(items.iter().all(|i| i.status == forwards::STOPPED));
    }
}
