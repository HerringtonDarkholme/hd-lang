use crate::contexts::{Contexts, Reach, UnitSet};
/// Query each dependency context in its graph order through the same lazy
/// fold the driver uses, without forcing the old readers' slice copies.
#[must_use]
pub fn unit_contexts(graph: &hd_project::ModuleGraph) -> Vec<UnitSet> {
    let contexts = Contexts::new(graph.uses.len());
    let own = |u| Reach {
        all: UnitSet::singleton(u),
        ..Reach::default()
    };
    let units = graph.order.iter();
    units.map(|&u| contexts.of(graph, [u], own).all).collect()
}
