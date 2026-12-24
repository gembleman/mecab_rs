use crate::ids::NodeId;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Stretch {
    pub(crate) node: NodeId,
    pub(crate) host_len: u32,
    pub(crate) cost: i32,
}

const _: () = assert!(size_of::<Stretch>() == 12);

pub(super) fn find(stretches: &[Stretch], index: usize) -> Option<&Stretch> {
    stretches
        .binary_search_by_key(&index, |stretch| stretch.node.index())
        .ok()
        .map(|found| &stretches[found])
}

#[inline(always)]
pub(super) fn cost_at(stretches: &[Stretch], index: usize) -> i32 {
    if stretches.is_empty() {
        return 0;
    }
    find(stretches, index).map_or(0, |stretch| stretch.cost)
}
