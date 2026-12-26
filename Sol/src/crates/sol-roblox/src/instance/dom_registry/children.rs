use std::collections::{HashMap, VecDeque};

use event_listener::{Event, EventListener};
use rbx_dom_weak::WeakDom;

use super::{DomId, lock};
use crate::instance::Instance;

const MAX_NAME_BYTES: usize = 256;
const MAX_INDEXES: usize = 4;
const INDEX_SIZE: std::ops::RangeInclusive<usize> = 64..=4096;

struct Lookup {
    parent: Instance,
    name: String,
    result: Option<Instance>,
    visited: usize,
}

struct ChildIndex {
    parent: Instance,
    first: HashMap<Box<str>, Instance>,
}

#[derive(Default)]
pub(super) struct ChildSearch {
    recent: VecDeque<Lookup>,
    indexes: VecDeque<ChildIndex>,
    changes: HashMap<DomId, Event>,
}

impl ChildSearch {
    pub(super) fn invalidate(&mut self, dom: DomId) {
        self.recent.retain(|entry| entry.parent.dom_id != dom);
        self.indexes.retain(|index| index.parent.dom_id != dom);
        if let Some(event) = self.changes.remove(&dom) {
            event.notify(usize::MAX);
        }
    }

    fn find(&mut self, dom: &WeakDom, parent: Instance, name: &str) -> Option<Instance> {
        let children = dom.get_by_ref(parent.dom_ref)?.children();
        // Avoid allocating for small lists or retaining arbitrarily large guest strings.
        let cacheable = children.len() >= 16 && name.len() <= MAX_NAME_BYTES;
        if cacheable {
            if let Some(index) = self.indexes.iter().find(|index| index.parent == parent) {
                return index.first.get(name).copied();
            }
            let mut distinct = 0;
            let mut scanned = 0;
            for entry in &self.recent {
                if entry.parent == parent {
                    if entry.name == name {
                        return entry.result;
                    }
                    distinct += 1;
                    scanned += entry.visited;
                }
            }
            // Don't rebuild on a few cheap hits near the front after every edit.
            if distinct >= 4 && scanned >= children.len() && INDEX_SIZE.contains(&children.len()) {
                self.recent.retain(|entry| entry.parent != parent);
                if self.indexes.len() == MAX_INDEXES {
                    self.indexes.pop_back();
                }
                let mut first = HashMap::with_capacity(children.len());
                for &id in children {
                    if let Some(child) = dom.get_by_ref(id)
                        && child.name.len() <= MAX_NAME_BYTES
                    {
                        first
                            .entry(Box::<str>::from(child.name.as_str()))
                            .or_insert_with(|| {
                                Instance::from_dom_instance(parent.dom_id, id, child)
                            });
                    }
                }
                let result = first.get(name).copied();
                self.indexes.push_front(ChildIndex { parent, first });
                return result;
            }
        }
        let mut visited = 0;
        let result = children.iter().find_map(|&id| {
            visited += 1;
            let child = dom.get_by_ref(id)?;
            (child.name == name).then(|| Instance::from_dom_instance(parent.dom_id, id, child))
        });
        if cacheable {
            if self.recent.len() == 8 {
                self.recent.pop_back();
            }
            self.recent.push_front(Lookup {
                parent,
                name: name.to_owned(),
                result,
                visited,
            });
        }
        result
    }
}

pub(in crate::instance) fn find_named_child(parent: Instance, name: &str) -> Option<Instance> {
    let registry = &mut *lock();
    let dom = registry.doms.get(&parent.dom_id)?;
    registry.children.find(dom, parent, name)
}

pub(in crate::instance) enum ChildState {
    Ready(Option<Instance>),
    Waiting(EventListener),
}

pub(in crate::instance) fn watch_child(parent: Instance, name: &str) -> ChildState {
    // Subscribe before releasing the lookup lock so a move cannot slip between them.
    let registry = &mut *lock();
    let Some(dom) = registry.doms.get(&parent.dom_id) else {
        return ChildState::Ready(None);
    };
    if dom.get_by_ref(parent.dom_ref).is_none() {
        return ChildState::Ready(None);
    }
    if let Some(child) = registry.children.find(dom, parent, name) {
        return ChildState::Ready(Some(child));
    }
    let event = registry.children.changes.entry(parent.dom_id).or_default();
    ChildState::Waiting(event.listen())
}

#[cfg(test)]
mod tests {
    use super::*;
    use event_listener::Listener;
    use std::time::Duration;

    #[test]
    fn only_tree_edits_wake_child_searches() {
        let dom = super::super::register(WeakDom::new(rbx_dom_weak::InstanceBuilder::new("ROOT")));
        let mut p = Instance::new_in_dom(dom, "Folder");
        let c = Instance::new_in_dom(dom, "Folder");
        let ChildState::Waiting(waiter) = watch_child(p, "next") else {
            panic!("missing child")
        };
        p.set_attribute("counter", rbx_dom_weak::types::Variant::Float64(1.0));
        assert_eq!(waiter.wait_timeout(Duration::ZERO), None);
        let ChildState::Waiting(waiter) = watch_child(p, "next") else {
            panic!("missing child")
        };
        c.set_parent(Some(p));
        assert_eq!(waiter.wait_timeout(Duration::ZERO), Some(()));
        p.destroy();
    }
}
