//! What has to change in the outline view for it to show other rows, so that it keeps all else.

use objc2::rc::Retained;
use objc2_app_kit::NSTableViewAnimationOptions;
use objc2_foundation::{NSIndexSet, NSInteger, NSMutableIndexSet, NSPoint};

use super::model::Model;
use super::{Shared, State};

pub(super) enum Plan {
    Nothing,
    Reload,
    Content(Vec<u64>),
    Structural {
        content: Vec<u64>,
        old_children: Vec<(Option<u64>, Vec<u64>)>,
    },
}

pub(super) fn plan_diff(old: &Model, new: &Model) -> Plan {
    if old.nodes.is_empty() {
        return if new.nodes.is_empty() {
            Plan::Nothing
        } else {
            Plan::Reload
        };
    }

    let mut content = Vec::new();
    let mut structural = old.roots.len() != new.roots.len() || old.nodes.len() != new.nodes.len();
    if !structural {
        structural = !old.child_keys(None).eq(new.child_keys(None));
        for key in new.preorder() {
            let (Some(old_node), Some(new_node)) = (old.node(key), new.node(key)) else {
                structural = true;
                break;
            };
            if old_node.content() != new_node.content() {
                content.push(key);
            }
            structural = structural || !old.child_keys(Some(key)).eq(new.child_keys(Some(key)));
        }
    }

    if structural {
        let mut old_children = vec![(None, old.child_keys(None).collect())];
        old_children.extend(
            old.preorder()
                .into_iter()
                .filter(|&key| {
                    new.node(key).is_some() && old.parent_key(key) == new.parent_key(key)
                })
                .map(|key| (Some(key), old.child_keys(Some(key)).collect())),
        );
        return Plan::Structural {
            content,
            old_children,
        };
    }
    if content.is_empty() {
        Plan::Nothing
    } else {
        Plan::Content(content)
    }
}

pub(super) fn apply_diff(state: &State, plan: Plan) {
    let outline = &state.shared.outline;
    let content = match plan {
        Plan::Nothing => return,
        Plan::Reload => return outline.reloadData(),
        Plan::Content(content) => content,
        Plan::Structural {
            content,
            old_children,
        } => {
            apply_structure(state, &old_children);
            content
        }
    };

    for key in content {
        unsafe { outline.reloadItem(Some(&state.shared.item(key))) };
    }
}

fn apply_structure(state: &State, old_children: &[(Option<u64>, Vec<u64>)]) {
    let outline = &state.shared.outline;
    let saved = SavedState::capture(state);
    outline.beginUpdates();
    for (parent, was) in old_children {
        diff_children(state, *parent, was);
    }
    outline.endUpdates();

    if outline.numberOfRows() != expected_rows(state) {
        outline.reloadData();
        saved.restore(state);
    }
}

fn diff_children(state: &State, parent: Option<u64>, was: &[u64]) {
    let outline = &state.shared.outline;
    let wanted: Vec<u64> = state.shared.model.borrow().child_keys(parent).collect();
    if was == wanted {
        return;
    }
    let parent_item = parent.map(|key| state.shared.item(key));
    let parent_item = parent_item.as_deref();

    let doomed = indexes_missing(was, &wanted);
    if doomed.count() > 0 {
        unsafe {
            outline.removeItemsAtIndexes_inParent_withAnimation(
                &doomed,
                parent_item,
                NSTableViewAnimationOptions::EffectNone,
            )
        };
    }

    let mut current: Vec<u64> = was
        .iter()
        .copied()
        .filter(|key| wanted.contains(key))
        .collect();
    let survivors: Vec<u64> = wanted
        .iter()
        .copied()
        .filter(|key| was.contains(key))
        .collect();
    for (target, key) in survivors.iter().enumerate() {
        if current.get(target) == Some(key) {
            continue;
        }
        let Some(from) = current.iter().position(|k| k == key) else {
            continue;
        };
        unsafe {
            outline.moveItemAtIndex_inParent_toIndex_inParent(
                from as NSInteger,
                parent_item,
                target as NSInteger,
                parent_item,
            )
        };
        let key = current.remove(from);
        current.insert(target, key);
    }

    let fresh = indexes_missing(&wanted, was);
    if fresh.count() > 0 {
        unsafe {
            outline.insertItemsAtIndexes_inParent_withAnimation(
                &fresh,
                parent_item,
                NSTableViewAnimationOptions::EffectNone,
            )
        };
    }
}

fn indexes_missing(keys: &[u64], from: &[u64]) -> Retained<NSMutableIndexSet> {
    let set = NSMutableIndexSet::new();
    for (index, key) in keys.iter().enumerate() {
        if !from.contains(key) {
            set.addIndex(index);
        }
    }
    set
}

pub(super) fn reveal(state: &State, key: u64) {
    let outline = &state.shared.outline;
    let ancestors: Vec<u64> = {
        let model = state.shared.model.borrow();
        std::iter::successors(model.parent_key(key), |&parent| model.parent_key(parent)).collect()
    };
    for parent in ancestors.into_iter().rev() {
        let item = state.shared.item(parent);
        if !unsafe { outline.isItemExpanded(Some(&item)) } {
            unsafe { outline.expandItem(Some(&item)) };
        }
    }
}

fn expected_rows(state: &State) -> NSInteger {
    let outline = &state.shared.outline;
    let model = state.shared.model.borrow();
    let mut total = 0;
    let mut stack: Vec<usize> = model.roots.iter().rev().copied().collect();
    while let Some(index) = stack.pop() {
        total += 1;
        let node = &model.nodes[index];
        if node.children.is_empty() {
            continue;
        }
        let item = state.shared.item(node.key);
        if unsafe { outline.isItemExpanded(Some(&item)) } {
            stack.extend(node.children.iter().rev());
        }
    }
    total
}

pub(super) struct SavedState {
    selected: Option<u64>,
    expanded: Vec<u64>,
    scroll: NSPoint,
}

impl SavedState {
    pub(super) fn capture(state: &State) -> Self {
        let outline = &state.shared.outline;
        let row = outline.selectedRow();
        let selected = (row >= 0)
            .then(|| outline.itemAtRow(row))
            .flatten()
            .map(|item| Shared::key_of_item(&item));
        let expanded = state
            .shared
            .model
            .borrow()
            .preorder()
            .into_iter()
            .filter(|&key| {
                let item = state.shared.item(key);
                unsafe { outline.isItemExpanded(Some(&item)) }
            })
            .collect();
        Self {
            selected,
            expanded,
            scroll: state.scroll.contentView().bounds().origin,
        }
    }

    pub(super) fn restore(&self, state: &State) {
        let outline = &state.shared.outline;
        let shared = &state.shared;
        let exists = |key: u64| shared.model.borrow().node(key).is_some();
        for &key in &self.expanded {
            if exists(key) {
                unsafe { outline.expandItem(Some(&shared.item(key))) };
            }
        }
        if let Some(key) = self.selected.filter(|&key| exists(key)) {
            let row = unsafe { outline.rowForItem(Some(&shared.item(key))) };
            if row >= 0 {
                shared.quietly(|| {
                    outline.selectRowIndexes_byExtendingSelection(
                        &NSIndexSet::indexSetWithIndex(row as usize),
                        false,
                    )
                });
            }
        }
        let clip = state.scroll.contentView();
        clip.scrollToPoint(self.scroll);
        state.scroll.reflectScrolledClipView(&clip);
    }
}
