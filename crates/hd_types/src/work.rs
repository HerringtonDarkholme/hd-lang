//! The type pool's part of the work counts that a run reports.

/// One type node walked by a fold that substitutes parameters
/// (`Types::subst`): one per node, not per memo hit.
pub(crate) fn type_node() {
    hd_base::work::add(hd_base::work::Counter::TypeNodes, 1);
}
