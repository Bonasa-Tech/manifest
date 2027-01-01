use bytemuck::{Pod, Zeroable};
use std::{cmp::Ordering, collections::HashSet};

use crate::{
    get_helper, get_mut_helper, trace, DataIndex, Get, HyperTreeData, HyperTreeReadOperations,
    HyperTreeWriteOperations, Payload, NIL,
};

pub const RBTREE_OVERHEAD_BYTES: usize = 16;

// Overview of all the structs and traits in this file. Skips some internal helpers.
//
// Public
//  struct RedBlackTree<'a, V: Payload>
//    fn new(data: &'a mut [u8], root_index: DataIndex, max_index: DataIndex) -> Self
//    GetRedBlackTreeReadOnlyData
//    GetRedBlackTreeData
//    HyperTreeWriteOperations
//  struct RedBlackTreeReadOnly<'a, V: Payload>
//    fn new(data: &'a [u8], root_index: DataIndex, max_index: DataIndex) -> Self
//    GetRedBlackTreeReadOnlyData
//
//  trait GetRedBlackTreeReadOnlyData<'a>
//    fn data(&self) -> &[u8];
//    fn root_index(&self) -> DataIndex;
//    fn max_index(&self) -> DataIndex;
//    RedBlackTreeReadOperationsHelpers
//    HyperTreeReadOperations
//    RedBlackTreeTestHelpers
//    HyperTreeData (and through it HyperTreeValueIteratorTrait)
//  trait GetRedBlackTreeData<'a>
//    fn data(&mut self) -> &mut [u8];
//    fn set_root_index(&mut self, root_index: DataIndex);
//    RedBlackTreeWriteOperationsHelpers
//  struct RBNode<V>
//    Ord
//    PartialOrd
//    PartialEq
//    Eq
//    fn get_payload_type(&self) -> u8
//    fn set_payload_type(&mut self, payload_type: u8)
//    fn get_mut_value(&mut self) -> &mut V
//    fn get_value(&self) -> &V
//
// Internal
//  trait RedBlackTreeReadOperationsHelpers<'a>
//    fn get_value<V: Payload>(&'a self, index: DataIndex) -> &'a V;
//    fn has_left<V: Payload>(&self, index: DataIndex) -> bool;
//    fn has_right<V: Payload>(&self, index: DataIndex) -> bool;
//    fn get_right_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
//    fn get_left_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
//    fn get_color<V: Payload>(&self, index: DataIndex) -> Color;
//    fn get_parent_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
//    fn is_left_child<V: Payload>(&self, index: DataIndex) -> bool;
//    fn is_right_child<V: Payload>(&self, index: DataIndex) -> bool;
//    fn get_child_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
//    fn is_internal<V: Payload>(&self, index: DataIndex) -> bool;
//    fn get_sibling_index<V: Payload>(&self, index: DataIndex, parent_index: DataIndex)
// trait RedBlackTreeWriteOperationsHelpers<'a>
//    fn set_color<V: Payload>(&mut self, index: DataIndex, color: Color);
//    fn set_parent_index<V: Payload>(&mut self, index: DataIndex, parent_index: DataIndex);
//    fn set_left_index<V: Payload>(&mut self, index: DataIndex, left_index: DataIndex);
//    fn set_right_index<V: Payload>(&mut self, index: DataIndex, right_index: DataIndex);
//    fn rotate_left<V: Payload>(&mut self, index: DataIndex);
//    fn rotate_right<V: Payload>(&mut self, index: DataIndex);
//    fn swap_node_with_successor<V: Payload>(&mut self, index_0: DataIndex, index_1: DataIndex);
//    fn update_parent_child<V: Payload>(&mut self, index: DataIndex) -> (DataIndex, DataIndex, Color);
// trait RedBlackTreeTestHelpers<'a, T: GetRedBlackTreeReadOnlyData<'a>>
//    fn node_iter<V: Payload>(&'a self) -> RedBlackTreeReadOnlyIterator<T, V>;
//    fn debug_print<V: Payload>(&'a self);
//    fn depth<V: Payload>(&'a self, index: DataIndex) -> i32;
//    fn verify_rb_tree<V: Payload>(&'a self);
//    fn num_black_nodes_through_root<V: Payload>(&'a self, index: DataIndex) -> i32;
// enum Color

/// A Red-Black tree which supports random access O(log n), insert O(log n),
/// delete O(log n), and get max O(1)
pub struct RedBlackTree<'a, V: Payload> {
    /// The address within data that the root node starts.
    root_index: DataIndex,
    /// Unowned byte array which contains all the data for this tree and possibly more.
    data: &'a mut [u8],

    /// Max allowing O(1) access for matching top of book.
    /// If this is initialized to NIL on a tree that is not empty, then do not
    /// update and just keep it as NIL. This feature is only useful for usage
    /// patterns that frequently visit the max.
    max_index: DataIndex,

    phantom: std::marker::PhantomData<&'a V>,
}

/// A Red-Black tree which supports random access O(log n) and get max O(1),
/// but does not require the data to be mutable.
pub struct RedBlackTreeReadOnly<'a, V: Payload> {
    /// The address within data that the root node starts.
    root_index: DataIndex,
    /// Unowned byte array which contains all the data for this tree and possibly more.
    data: &'a [u8],

    /// Max allowing O(1) access for matching top of book.
    /// If this is initialized to NIL on a tree that is not empty, then do not
    /// update and just keep it as NIL. This feature is only useful for usage
    /// patterns that frequently visit the max.
    max_index: DataIndex,

    phantom: std::marker::PhantomData<&'a V>,
}

/// Decision at a single node during a custom read-only tree lookup.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LookupStep {
    Match,
    Left,
    Right,
    EqualNoMatch,
}

impl<'a, V: Payload> RedBlackTreeReadOnly<'a, V> {
    /// Walk the tree using a single per-node decision callback.
    pub fn lookup_index_step(&self, step: &impl Fn(&V) -> LookupStep) -> DataIndex {
        let mut index = self.root_index;
        while index != NIL {
            let node = get_helper::<RBNode<V>>(self.data, index);
            match step(&node.value) {
                LookupStep::Match => return index,
                LookupStep::Left => index = node.left,
                LookupStep::Right => index = node.right,
                LookupStep::EqualNoMatch => {
                    let left = Self::new(self.data, node.left, NIL).lookup_index_step(step);
                    if left != NIL {
                        return left;
                    }
                    index = node.right;
                }
            }
        }
        NIL
    }

    /// Search for a matching entry, checking the cached maximum first.
    ///
    /// - `step(node)` compares `node` to the search key and tests identity in
    ///   one pass.
    /// - `strictly_past_max(max_node)` returns true when `target > max_node`
    ///   in tree order AND no entry in the tree (including any off-by-one
    ///   neighbors) can match `target`.
    /// - `strictly_greater_than_max(max_node)` returns true when
    ///   `target > max_node` in tree order.
    ///
    /// Returns `(matched_index, can_append_at_max)`. When `matched_index == NIL`
    /// and `can_append_at_max == true`, the caller can insert via
    /// `RedBlackTree::insert_at_max_with_payload_type` without descending again.
    pub fn lookup_index_with_max_hint(
        &self,
        step: &impl Fn(&V) -> LookupStep,
        strictly_past_max: &impl Fn(&V) -> bool,
        strictly_greater_than_max: &impl Fn(&V) -> bool,
    ) -> (DataIndex, bool) {
        if self.root_index == NIL {
            return (NIL, true);
        }
        let mut can_append_at_max = false;
        if self.max_index != NIL {
            let max_node = get_helper::<RBNode<V>>(self.data, self.max_index);
            if max_node.right == NIL {
                if strictly_past_max(&max_node.value) {
                    return (NIL, true);
                }
                if strictly_greater_than_max(&max_node.value) {
                    can_append_at_max = true;
                }
            }
            if matches!(step(&max_node.value), LookupStep::Match) {
                return (self.max_index, false);
            }
        }
        let found = self.lookup_index_step(step);
        (found, found == NIL && can_append_at_max)
    }

    /// Find an entry using a tree-order comparison and an identity predicate.
    /// `compare` compares the stored value to the search key in the tree's
    /// ordering. Only entries that compare equal are passed to `matches`.
    /// Equal keys can occur in either subtree after rotations.
    pub fn lookup_index_by(
        &self,
        compare: &impl Fn(&V) -> Ordering,
        matches: &impl Fn(&V) -> bool,
    ) -> DataIndex {
        let mut index = self.root_index;
        while index != NIL {
            let node = get_helper::<RBNode<V>>(self.data, index);
            match compare(&node.value) {
                Ordering::Greater => index = node.left,
                Ordering::Less => index = node.right,
                Ordering::Equal => {
                    if matches(&node.value) {
                        return index;
                    }
                    let left =
                        Self::new(self.data, node.left, NIL).lookup_index_by(compare, matches);
                    if left != NIL {
                        return left;
                    }
                    index = node.right;
                }
            }
        }
        NIL
    }

    /// Creates a new RedBlackTree. Does not mutate data yet. Assumes the actual
    /// data in data is already well formed as a red black tree.
    /// It is necessary to persist the root_index to re-initialize a tree, storing
    /// the max_index is recommended when in-order iteration is performance critical.
    ///
    /// Depending on the index args this will behave differently:
    ///
    /// root=NIL: initializes an empty tree, get_max() is defined
    ///
    /// root!=NIL max=NIL: initializes an existing tree, get_max() is undefined &
    ///                    iter() will dynamically lookup the maximum
    ///
    /// root!=NIL max!=NIL: initializes an existing tree, get_max() is defined
    pub fn new(data: &'a [u8], root_index: DataIndex, max_index: DataIndex) -> Self {
        RedBlackTreeReadOnly::<V> {
            root_index,
            data,
            max_index,
            phantom: std::marker::PhantomData,
        }
    }
}

/// Validates all offsets and links reachable from an account-backed tree before
/// callers use the zero-copy traversal API on untrusted RPC bytes.
pub fn validate_red_black_tree<V: Payload>(
    data: &[u8],
    root_index: DataIndex,
    max_index: DataIndex,
) -> Result<(), &'static str> {
    validate_red_black_tree_with::<V>(data, root_index, max_index, |_| Ok(()))
}

/// Validate a tree and check each payload before invoking its ordering methods.
/// Use this when a payload's comparator assumes a valid type or book side.
/// Every bound has already passed `validate_value` before it is compared.
pub fn validate_red_black_tree_with<V: Payload>(
    data: &[u8],
    root_index: DataIndex,
    max_index: DataIndex,
    validate_value: impl Fn(&V) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    if root_index == NIL {
        return if max_index == NIL {
            Ok(())
        } else {
            Err("empty tree has a max node")
        };
    }

    let mut stack: Vec<(DataIndex, DataIndex, Option<V>, Option<V>, u32)> =
        vec![(root_index, NIL, None, None, 0)];
    let mut seen = HashSet::new();
    let mut expected_black_height: Option<u32> = None;
    while let Some((index, expected_parent, lower_bound, upper_bound, black_height)) = stack.pop() {
        if index == NIL {
            let leaf_black_height: u32 = black_height + 1;
            match expected_black_height {
                Some(expected) if expected != leaf_black_height => {
                    return Err("tree has inconsistent black height")
                }
                None => expected_black_height = Some(leaf_black_height),
                _ => {}
            }
            continue;
        }
        let offset = index as usize;
        let end = offset
            .checked_add(core::mem::size_of::<RBNode<V>>())
            .ok_or("tree node offset overflow")?;
        if offset % 8 != 0 || end > data.len() {
            return Err("tree node offset is out of bounds or misaligned");
        }
        if !seen.insert(index) {
            return Err("tree contains a cycle or duplicate child");
        }
        let node: RBNode<V> = crate::read_unaligned::<RBNode<V>>(&data[offset..end]);
        if node.color != Color::Black && node.color != Color::Red {
            return Err("tree node has invalid color");
        }
        if index == root_index && node.color != Color::Black {
            return Err("tree root is not black");
        }
        if node.parent != expected_parent {
            return Err("tree node has inconsistent parent");
        }
        validate_value(&node.value)?;
        // Equal values are inserted on the left, but rotations can move them
        // to either subtree without changing their in-order priority.
        if lower_bound.is_some_and(|lower| node.value < lower)
            || upper_bound.is_some_and(|upper| node.value > upper)
        {
            return Err("tree violates binary-search ordering");
        }
        if node.color == Color::Red {
            for child_index in [node.left, node.right] {
                if child_index != NIL {
                    let child_offset: usize = child_index as usize;
                    let child_end: usize = child_offset
                        .checked_add(core::mem::size_of::<RBNode<V>>())
                        .ok_or("tree node offset overflow")?;
                    if child_offset % 8 != 0 || child_end > data.len() {
                        return Err("tree node offset is out of bounds or misaligned");
                    }
                    let child: RBNode<V> =
                        crate::read_unaligned::<RBNode<V>>(&data[child_offset..child_end]);
                    if child.color == Color::Red {
                        return Err("red tree node has a red child");
                    }
                }
            }
        }
        let next_black_height: u32 = black_height + u32::from(node.color == Color::Black);
        stack.push((
            node.left,
            index,
            lower_bound,
            Some(node.value),
            next_black_height,
        ));
        stack.push((
            node.right,
            index,
            Some(node.value),
            upper_bound,
            next_black_height,
        ));
    }
    let mut computed_max_index: DataIndex = root_index;
    loop {
        let offset: usize = computed_max_index as usize;
        let end: usize = offset + core::mem::size_of::<RBNode<V>>();
        let node: RBNode<V> = crate::read_unaligned::<RBNode<V>>(&data[offset..end]);
        if node.right == NIL {
            break;
        }
        computed_max_index = node.right;
    }
    // NIL explicitly means the caller did not cache a maximum and will use
    // dynamic lookup. When a cached index is supplied, it must be exact.
    if max_index != NIL && max_index != computed_max_index {
        return Err("tree max node is not the rightmost node");
    }
    Ok(())
}

// Specific to red black trees and not all data structures. Implementing this
// gets a lot of other stuff for free.
pub trait GetRedBlackTreeReadOnlyData<'a> {
    fn data(&self) -> &[u8];
    fn root_index(&self) -> DataIndex;
    fn max_index(&self) -> DataIndex;
}

impl<'a, V: Payload> GetRedBlackTreeReadOnlyData<'a> for RedBlackTreeReadOnly<'a, V> {
    fn data(&self) -> &[u8] {
        self.data
    }
    fn root_index(&self) -> DataIndex {
        self.root_index
    }
    fn max_index(&self) -> DataIndex {
        self.max_index
    }
}

impl<'a, V: Payload> GetRedBlackTreeReadOnlyData<'a> for RedBlackTree<'a, V> {
    fn data(&self) -> &[u8] {
        self.data
    }
    fn root_index(&self) -> DataIndex {
        self.root_index
    }
    fn max_index(&self) -> DataIndex {
        self.max_index
    }
}
pub trait GetRedBlackTreeData<'a> {
    fn data(&mut self) -> &mut [u8];
    fn set_root_index(&mut self, root_index: DataIndex);
}
impl<'a, V: Payload> GetRedBlackTreeData<'a> for RedBlackTree<'a, V> {
    fn data(&mut self) -> &mut [u8] {
        self.data
    }
    fn set_root_index(&mut self, root_index: DataIndex) {
        self.root_index = root_index;
    }
}

// Public just for certora.
#[cfg(feature = "certora")]
pub trait RedBlackTreeReadOperationsHelpers<'a> {
    fn get_value<V: Payload>(&'a self, index: DataIndex) -> &'a V;
    fn has_left<V: Payload>(&self, index: DataIndex) -> bool;
    fn has_right<V: Payload>(&self, index: DataIndex) -> bool;
    fn get_right_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
    fn get_left_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
    fn get_color<V: Payload>(&self, index: DataIndex) -> Color;
    fn get_parent_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
    fn is_left_child<V: Payload>(&self, index: DataIndex) -> bool;
    fn is_right_child<V: Payload>(&self, index: DataIndex) -> bool;
    fn get_child_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
    fn is_internal<V: Payload>(&self, index: DataIndex) -> bool;
    fn get_sibling_index<V: Payload>(&self, index: DataIndex, parent_index: DataIndex)
        -> DataIndex;
}
#[cfg(not(feature = "certora"))]
pub(crate) trait RedBlackTreeReadOperationsHelpers<'a> {
    fn get_value<V: Payload>(&'a self, index: DataIndex) -> &'a V;
    #[cfg(any(test, feature = "fuzz"))]
    fn has_left<V: Payload>(&self, index: DataIndex) -> bool;
    #[cfg(any(test, feature = "fuzz"))]
    fn has_right<V: Payload>(&self, index: DataIndex) -> bool;
    fn get_right_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
    fn get_left_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
    fn get_color<V: Payload>(&self, index: DataIndex) -> Color;
    fn get_parent_index<V: Payload>(&self, index: DataIndex) -> DataIndex;
    fn is_left_child<V: Payload>(&self, index: DataIndex) -> bool;
    #[cfg(test)]
    fn is_right_child<V: Payload>(&self, index: DataIndex) -> bool;
    fn is_internal<V: Payload>(&self, index: DataIndex) -> bool;
}

impl<'a, T> RedBlackTreeReadOperationsHelpers<'a> for T
where
    T: GetRedBlackTreeReadOnlyData<'a>,
{
    fn get_value<V: Payload>(&'a self, index: DataIndex) -> &'a V {
        debug_assert_ne!(index, NIL);
        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index);
        &node.value
    }
    #[cfg(any(test, feature = "fuzz", feature = "certora"))]
    fn has_left<V: Payload>(&self, index: DataIndex) -> bool {
        debug_assert_ne!(index, NIL);
        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index);
        node.left != NIL
    }
    #[cfg(any(test, feature = "fuzz", feature = "certora"))]
    fn has_right<V: Payload>(&self, index: DataIndex) -> bool {
        debug_assert_ne!(index, NIL);
        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index);
        node.right != NIL
    }
    fn get_color<V: Payload>(&self, index: DataIndex) -> Color {
        if index == NIL {
            return Color::Black;
        }
        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index);
        node.color
    }
    fn get_right_index<V: Payload>(&self, index: DataIndex) -> DataIndex {
        if index == NIL {
            return NIL;
        }
        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index);
        node.right
    }
    fn get_left_index<V: Payload>(&self, index: DataIndex) -> DataIndex {
        if index == NIL {
            return NIL;
        }
        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index);
        node.left
    }
    fn get_parent_index<V: Payload>(&self, index: DataIndex) -> DataIndex {
        if index == NIL {
            return NIL;
        }
        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index);
        node.parent
    }

    fn is_left_child<V: Payload>(&self, index: DataIndex) -> bool {
        if index == self.root_index() {
            return false;
        }
        let parent_index: DataIndex = self.get_parent_index::<V>(index);
        self.get_left_index::<V>(parent_index) == index
    }
    #[cfg(any(test, feature = "certora"))]
    fn is_right_child<V: Payload>(&self, index: DataIndex) -> bool {
        if index == self.root_index() {
            return false;
        }
        let parent_index: DataIndex = self.get_parent_index::<V>(index);
        self.get_right_index::<V>(parent_index) == index
    }
    #[cfg(feature = "certora")]
    fn get_child_index<V: Payload>(&self, index: DataIndex) -> DataIndex {
        debug_assert_ne!(index, NIL);
        // Assert that there are not both. This is getting the unique child.
        debug_assert!(!(self.has_left::<V>(index) && self.has_right::<V>(index)));

        let left_child_index: DataIndex = self.get_left_index::<V>(index);
        let child_index: DataIndex = if left_child_index != NIL {
            left_child_index
        } else {
            self.get_right_index::<V>(index)
        };
        child_index
    }

    fn is_internal<V: Payload>(&self, index: DataIndex) -> bool {
        debug_assert_ne!(index, NIL);
        self.get_right_index::<V>(index) != NIL && self.get_left_index::<V>(index) != NIL
    }

    #[cfg(feature = "certora")]
    fn get_sibling_index<V: Payload>(
        &self,
        index: DataIndex,
        parent_index: DataIndex,
    ) -> DataIndex {
        debug_assert_ne!(parent_index, NIL);
        let parent_left_child_index: DataIndex = self.get_left_index::<V>(parent_index);
        if parent_left_child_index == index {
            self.get_right_index::<V>(parent_index)
        } else {
            parent_left_child_index
        }
    }
}

// Public just for certora.
#[cfg(feature = "certora")]
pub trait RedBlackTreeWriteOperationsHelpers<'a> {
    fn set_color<V: Payload>(&mut self, index: DataIndex, color: Color);
    fn set_parent_index<V: Payload>(&mut self, index: DataIndex, parent_index: DataIndex);
    fn set_left_index<V: Payload>(&mut self, index: DataIndex, left_index: DataIndex);
    fn set_right_index<V: Payload>(&mut self, index: DataIndex, right_index: DataIndex);
    fn rotate_left<V: Payload>(&mut self, index: DataIndex);
    fn rotate_right<V: Payload>(&mut self, index: DataIndex);
    fn swap_node_with_successor<V: Payload>(&mut self, index_0: DataIndex, index_1: DataIndex);
    fn update_parent_child<V: Payload>(
        &mut self,
        index: DataIndex,
    ) -> (DataIndex, DataIndex, Color);
}
#[cfg(not(feature = "certora"))]
pub(crate) trait RedBlackTreeWriteOperationsHelpers<'a> {
    fn set_color<V: Payload>(&mut self, index: DataIndex, color: Color);
    fn set_parent_index<V: Payload>(&mut self, index: DataIndex, parent_index: DataIndex);
    fn set_left_index<V: Payload>(&mut self, index: DataIndex, left_index: DataIndex);
    fn set_right_index<V: Payload>(&mut self, index: DataIndex, right_index: DataIndex);
    fn rotate_left<V: Payload>(&mut self, index: DataIndex);
    fn rotate_right<V: Payload>(&mut self, index: DataIndex);
    fn swap_node_with_successor<V: Payload>(&mut self, index_0: DataIndex, index_1: DataIndex);
    fn update_parent_child<V: Payload>(
        &mut self,
        index: DataIndex,
    ) -> (DataIndex, DataIndex, Color);
}
impl<'a, T> RedBlackTreeWriteOperationsHelpers<'a> for T
where
    T: GetRedBlackTreeData<'a>
        + RedBlackTreeReadOperationsHelpers<'a>
        + GetRedBlackTreeReadOnlyData<'a>,
{
    fn set_color<V: Payload>(&mut self, index: DataIndex, color: Color) {
        if index == NIL {
            return;
        }
        let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), index);
        node.color = color;
    }
    fn set_parent_index<V: Payload>(&mut self, index: DataIndex, parent_index: DataIndex) {
        if index == NIL {
            return;
        }
        let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), index);
        node.parent = parent_index;
    }
    fn set_left_index<V: Payload>(&mut self, index: DataIndex, left_index: DataIndex) {
        if index == NIL {
            return;
        }
        let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), index);
        node.left = left_index;
    }
    fn set_right_index<V: Payload>(&mut self, index: DataIndex, right_index: DataIndex) {
        if index == NIL {
            return;
        }
        let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), index);
        node.right = right_index;
    }

    fn rotate_left<V: Payload>(&mut self, index: DataIndex) {
        // Left rotate of G
        //
        //         GG                     GG
        //         |                      |
        //         G                      P
        //       /   \                  /   \
        //      U     P     --->      G      X
        //          /   \           /   \
        //        Y      X        U       Y

        let g_index: DataIndex = index;
        let g_node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), g_index);
        let (p_index, gg_index): (DataIndex, DataIndex) = (g_node.right, g_node.parent);

        // P
        let y_index: DataIndex = {
            // Does not use the helpers to avoid redundant NIL checks.
            let p_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), p_index);
            let y_index: DataIndex = p_node.left;
            p_node.parent = gg_index;
            p_node.left = g_index;
            y_index
        };

        // Y
        self.set_parent_index::<V>(y_index, g_index);

        // G
        {
            let g_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), g_index);
            g_node.parent = p_index;
            g_node.right = y_index;
        }

        // X

        // GG
        if gg_index == NIL {
            self.set_root_index(p_index);
        } else {
            let gg_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), gg_index);
            if gg_node.left == g_index {
                gg_node.left = p_index;
            } else {
                debug_assert_eq!(gg_node.right, g_index);
                gg_node.right = p_index;
            }
        }

        // U
        // Unchanged, just included for completeness
    }

    fn rotate_right<V: Payload>(&mut self, index: DataIndex) {
        // Right rotate of G
        //
        //         GG                     GG
        //         |                      |
        //         G                      P
        //       /   \                  /   \
        //      P     U     --->      X       G
        //    /  \                          /   \
        //  X     Y                       Y       U

        let g_index: DataIndex = index;
        let g_node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), g_index);
        let (p_index, gg_index): (DataIndex, DataIndex) = (g_node.left, g_node.parent);

        // P
        let y_index: DataIndex = {
            // Does not use the helpers to avoid redundant NIL checks.
            let p_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), p_index);
            let y_index: DataIndex = p_node.right;
            p_node.parent = gg_index;
            p_node.right = g_index;
            y_index
        };

        // Y
        self.set_parent_index::<V>(y_index, g_index);

        // X

        // G
        {
            let g_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), g_index);
            g_node.parent = p_index;
            g_node.left = y_index;
        }

        // GG
        if gg_index == NIL {
            self.set_root_index(p_index);
        } else {
            let gg_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), gg_index);
            if gg_node.left == g_index {
                gg_node.left = p_index;
            } else {
                debug_assert_eq!(gg_node.right, g_index);
                gg_node.right = p_index;
            }
        }

        // U
        // Unchanged, just included for completeness
    }

    fn swap_node_with_successor<V: Payload>(&mut self, index_0: DataIndex, index_1: DataIndex) {
        // The left-leaning tree also uses this helper with a NIL successor.
        // Preserve the field helpers' NIL semantics while reading each real
        // node only once.
        let (parent_0, left_0, right_0, color_0) = if index_0 == NIL {
            (NIL, NIL, NIL, Color::Black)
        } else {
            let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index_0);
            (node.parent, node.left, node.right, node.color)
        };
        let (parent_1, left_1, right_1, color_1) = if index_1 == NIL {
            (NIL, NIL, NIL, Color::Black)
        } else {
            let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index_1);
            (node.parent, node.left, node.right, node.color)
        };

        if index_0 != NIL && parent_1 == index_0 {
            // The successor is the immediate right child. Write the final
            // links directly instead of creating and repairing self-links.
            {
                let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), index_0);
                node.left = left_1;
                node.right = right_1;
                node.parent = index_1;
                node.color = color_1;
            }
            {
                let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), index_1);
                node.left = left_0;
                node.right = index_0;
                node.parent = parent_0;
                node.color = color_0;
            }
            self.set_parent_index::<V>(left_0, index_1);
            self.set_parent_index::<V>(left_1, index_0);
            self.set_parent_index::<V>(right_1, index_0);
            if parent_0 == NIL {
                self.set_root_index(index_1);
            } else {
                let parent: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), parent_0);
                if parent.left == index_0 {
                    parent.left = index_1;
                } else {
                    debug_assert_eq!(parent.right, index_0);
                    parent.right = index_1;
                }
            }
            return;
        }

        let is_left_0: bool = self.is_left_child::<V>(index_0);
        let is_left_1: bool = self.is_left_child::<V>(index_1);

        // Setting the above parent coming down for both.
        if is_left_0 {
            self.set_left_index::<V>(parent_0, index_1);
        } else {
            self.set_right_index::<V>(parent_0, index_1);
        }
        if is_left_1 {
            self.set_left_index::<V>(parent_1, index_0);
        } else {
            self.set_right_index::<V>(parent_1, index_0);
        }

        // Update each node's metadata together, leaving each payload at its
        // original address.
        if index_0 != NIL {
            let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), index_0);
            node.left = left_1;
            node.right = right_1;
            node.parent = parent_1;
            node.color = color_1;
        }
        if index_1 != NIL {
            let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), index_1);
            node.left = left_0;
            node.right = right_0;
            node.parent = parent_0;
            node.color = color_0;
        }

        self.set_parent_index::<V>(left_0, index_1);
        self.set_parent_index::<V>(left_1, index_0);
        self.set_parent_index::<V>(right_0, index_1);
        self.set_parent_index::<V>(right_1, index_0);

        if parent_1 == index_0 {
            self.set_parent_index::<V>(index_0, index_1);
            self.set_parent_index::<V>(index_1, parent_0);
            self.set_right_index::<V>(index_1, index_0);
        }

        // Should not happen because we only swap with successor of an
        // internal node. Root is a successor of a leaf.
        debug_assert_ne!(self.root_index(), index_1);
        if self.root_index() == index_0 {
            self.set_root_index(index_1);
        }
    }

    // Splice out a node with at most one child. Return its child, parent,
    // and original color so deletion repair can reuse the same reads.
    fn update_parent_child<V: Payload>(
        &mut self,
        index: DataIndex,
    ) -> (DataIndex, DataIndex, Color) {
        debug_assert_ne!(index, NIL);
        debug_assert!(!self.is_internal::<V>(index));

        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index);
        let parent_index: DataIndex = node.parent;
        let removed_color: Color = node.color;
        let child_index: DataIndex = if node.left != NIL {
            node.left
        } else {
            node.right
        };

        trace!("TREE update parent child {parent_index}<-{index}<-{child_index}");
        self.set_parent_index::<V>(child_index, parent_index);
        if parent_index == NIL {
            self.set_root_index(child_index);
        } else {
            // The parent is already known, so inspect and update its link
            // in the same access instead of following the child back up.
            let parent: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data(), parent_index);
            if parent.left == index {
                parent.left = child_index;
            } else {
                debug_assert_eq!(parent.right, index);
                parent.right = child_index;
            }
        }
        (child_index, parent_index, removed_color)
    }
}

impl<'a, T> HyperTreeReadOperations<'a> for T
where
    T: GetRedBlackTreeReadOnlyData<'a>,
{
    /// Lookup the index of a given value.
    fn lookup_index<V: Payload>(&'a self, value: &V) -> DataIndex {
        // One read of the node per level. The field accessors each fetch the
        // node again, and this descent asked for the value twice, then for a
        // child's existence, then for the child, so a lookup cost four or five
        // fetches per level where it needs one. Every insert and every removal
        // by value walks this.
        let mut current_index: DataIndex = self.root_index();

        while current_index != NIL {
            let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), current_index);

            if node.value == *value {
                return current_index;
            }
            if node.value > *value {
                current_index = node.left;
            } else if node.value < *value {
                current_index = node.right;
            } else {
                // Ordered the same but not equal, so an equal key can sit in
                // either subtree and both have to be searched.
                let (left_index, right_index): (DataIndex, DataIndex) = (node.left, node.right);
                let left_lookup: DataIndex =
                    RedBlackTreeReadOnly::<V>::new(self.data(), left_index, NIL)
                        .lookup_index(value);
                if left_lookup != NIL {
                    return left_lookup;
                }
                return RedBlackTreeReadOnly::<V>::new(self.data(), right_index, NIL)
                    .lookup_index(value);
            }
        }
        NIL
    }

    fn lookup_max_index<V: Payload>(&'a self) -> DataIndex {
        let mut current_index = self.root_index();
        if current_index == NIL {
            return NIL;
        }
        loop {
            let right_index = self.get_right_index::<V>(current_index);
            if right_index == NIL {
                return current_index;
            }
            current_index = right_index;
        }
    }

    /// Get the max index. If a tree set this to NIL on a non-empty tree, this
    /// will always be NIL.
    fn get_max_index(&self) -> DataIndex {
        self.max_index()
    }

    /// Get the current root index.
    fn get_root_index(&self) -> DataIndex {
        self.root_index()
    }

    /// Get the previous index. This walks the tree, so does not care about equal keys.
    #[inline(always)]
    fn get_next_lower_index<V: Payload>(&'a self, index: DataIndex) -> DataIndex {
        if index == NIL {
            return NIL;
        }
        // A read per node rather than per field. Walking the book takes this
        // step for every order it passes, and the field accessors fetch the
        // node again for each field they return.
        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index);

        // The predecessor is the rightmost node of the left subtree.
        if node.left != NIL {
            let mut current_index: DataIndex = node.left;
            loop {
                let current: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), current_index);
                if current.right == NIL {
                    return current_index;
                }
                current_index = current.right;
            }
        }

        // Otherwise it is above: climb while this node is a left child.
        let root_index: DataIndex = self.root_index();
        let mut current_index: DataIndex = index;
        let mut parent_index: DataIndex = node.parent;
        while current_index != root_index {
            let parent: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), parent_index);
            if parent.left != current_index {
                break;
            }
            current_index = parent_index;
            parent_index = parent.parent;
        }
        if current_index == root_index {
            return NIL;
        }
        parent_index
    }

    /// Get the next index. This walks the tree, so does not care about equal
    /// keys. Used to swap an internal node with the next leaf, when insert
    /// or delete points at an internal node.
    /// It should never be called on leaf nodes.
    fn get_next_higher_index<V: Payload>(&'a self, index: DataIndex) -> DataIndex {
        debug_assert!(index != NIL);
        // A read per node, as above.
        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), index);
        debug_assert!(node.right != NIL);
        let mut current_index: DataIndex = node.right;
        loop {
            let current: &RBNode<V> = get_helper::<RBNode<V>>(self.data(), current_index);
            if current.left == NIL {
                return current_index;
            }
            current_index = current.left;
        }
    }
}

#[cfg(any(test, feature = "fuzz", feature = "trace"))]
pub trait RedBlackTreeTestHelpers<'a, T: GetRedBlackTreeReadOnlyData<'a>> {
    fn node_iter<V: Payload>(&'a self) -> RedBlackTreeReadOnlyIterator<'a, T, V>;
    fn depth<V: Payload>(&'a self, index: DataIndex) -> i32;
    #[cfg(test)]
    fn max_depth<V: Payload>(&'a self) -> i32;
    #[cfg(test)]
    fn x<V: Payload>(&'a self, index: DataIndex) -> i32;
    #[cfg(test)]
    fn pretty_print<V: Payload>(&'a self);
    fn debug_print<V: Payload>(&'a self);
    fn verify_rb_tree<V: Payload>(&'a self);
    fn num_black_nodes_through_root<V: Payload>(&'a self, index: DataIndex) -> i32;
}

#[cfg(any(test, feature = "fuzz"))]
impl<'a, T> RedBlackTreeTestHelpers<'a, T> for T
where
    T: GetRedBlackTreeReadOnlyData<'a>,
{
    /// Sorted iterator starting from the min.
    fn node_iter<V: Payload>(&'a self) -> RedBlackTreeReadOnlyIterator<'a, T, V> {
        RedBlackTreeReadOnlyIterator {
            tree: self,
            index: self.get_max_index(),
            phantom: std::marker::PhantomData,
        }
    }

    // Only used in pretty printing, so can be slow
    fn depth<V: Payload>(&'a self, index: DataIndex) -> i32 {
        let mut depth = -1;
        let mut current_index: DataIndex = index;
        while current_index != NIL {
            current_index = self.get_parent_index::<V>(current_index);
            depth += 1;
        }
        depth
    }
    #[cfg(test)]
    fn max_depth<V: Payload>(&'a self) -> i32 {
        let max_depth: i32 = self
            .node_iter::<V>()
            .fold(0, |a, b| a.max(self.depth::<V>(b.0)));
        max_depth
    }
    #[cfg(test)]
    fn x<V: Payload>(&'a self, index: DataIndex) -> i32 {
        // Max depth
        let max_depth: i32 = self.max_depth::<V>();

        let mut x: i32 = 0;
        let mut current_index: DataIndex = index;
        while current_index != NIL {
            if self.is_left_child::<V>(current_index) {
                x -= i32::pow(2, (max_depth - self.depth::<V>(current_index)) as u32);
            }
            if self.is_right_child::<V>(current_index) {
                x += i32::pow(2, (max_depth - self.depth::<V>(current_index)) as u32);
            }
            current_index = self.get_parent_index::<V>(current_index);
        }
        x
    }

    #[cfg(test)]
    fn pretty_print<V: Payload>(&'a self) {
        // Get the max depth and max / min X
        let max_depth: i32 = self
            .node_iter::<V>()
            .fold(0, |a, b| a.max(self.depth::<V>(b.0)));
        let max_x: i32 = self
            .node_iter::<V>()
            .fold(0, |a, b| a.max(self.x::<V>(b.0)));
        let min_x: i32 = self
            .node_iter::<V>()
            .fold(0, |a, b| a.min(self.x::<V>(b.0)));
        trace!("=========Pretty Print===========");
        for y in 0..(max_depth + 1) {
            let mut row_str: String = String::new();
            for x in (min_x)..(max_x + 1) {
                let mut found: bool = false;
                for (index, node) in self.node_iter::<V>() {
                    if self.depth::<V>(index) == y && self.x::<V>(index) == x {
                        found = true;
                        let str = &format!("{:<5}", node);
                        if node.color == Color::Red {
                            // Cannot use with sbf. Enable when debugging
                            // locally without sbf.
                            #[cfg(colored)]
                            {
                                use colored::Colorize;
                                row_str += &format!("{}", str.red());
                            }
                            #[cfg(not(colored))]
                            {
                                row_str += str;
                            }
                        } else {
                            #[cfg(colored)]
                            {
                                use colored::Colorize;
                                row_str += &format!("{}", str.black());
                            }
                            #[cfg(not(colored))]
                            {
                                row_str += str;
                            }
                        }
                    }
                }
                if !found {
                    row_str += &format!("{:<8}", "");
                }
            }
            trace!("{}", row_str);
        }
        let mut end: String = String::new();
        for _x in (min_x)..(max_x + 1) {
            end += "=====";
        }
        trace!("{}", end);
    }

    fn debug_print<V: Payload>(&'a self) {
        trace!("====== Hypertree ======");

        for (index, node) in self.node_iter::<V>() {
            let mut row_str: String = String::new();

            row_str += &"  ".repeat(self.depth::<V>(index) as usize);

            row_str += if node.parent == NIL {
                "- "
            } else {
                if self.is_left_child::<V>(index) {
                    "└ "
                } else {
                    "┌ "
                }
            };

            let color: char = if node.color == Color::Black { 'B' } else { 'R' };
            let str: &String = &format!("{color}:{index}:{node}");
            if node.color == Color::Red {
                // Cannot use with sbf. Enable when debugging
                // locally without sbf.
                #[cfg(colored)]
                {
                    use colored::Colorize;
                    row_str += &format!("{}", str.red());
                }
                #[cfg(not(colored))]
                {
                    row_str += str;
                }
            } else {
                row_str += str;
            }
            trace!("{}", row_str);
        }

        trace!("=======================");
    }

    fn verify_rb_tree<V: Payload>(&'a self) {
        // Verify that all leaf nodes have the same number of black nodes to the root.
        let mut num_black: Option<i32> = None;

        for (index, node) in self.node_iter::<V>() {
            // Verify that all red nodes only have black children
            if node.color == Color::Red {
                assert_eq!(
                    self.get_color::<V>(self.get_left_index::<V>(index)),
                    Color::Black
                );
                assert_eq!(
                    self.get_color::<V>(self.get_right_index::<V>(index)),
                    Color::Black
                );
            }

            if !self.has_left::<V>(index) || !self.has_right::<V>(index) {
                match num_black {
                    Some(num_black) => {
                        assert_eq!(num_black, self.num_black_nodes_through_root::<V>(index))
                    }
                    #[allow(unused_assignments)] // the compiler has issues with "match"
                    None => num_black = Some(self.num_black_nodes_through_root::<V>(index)),
                }
            }
        }
    }

    fn num_black_nodes_through_root<V: Payload>(&'a self, index: DataIndex) -> i32 {
        let mut num_black_nodes: i32 = 0;
        let mut current_index: DataIndex = index;

        while current_index != NIL {
            if self.get_color::<V>(current_index) == Color::Black {
                num_black_nodes += 1;
            }
            current_index = self.get_parent_index::<V>(current_index);
        }
        num_black_nodes
    }
}

impl<'a, T> HyperTreeData<'a> for T
where
    T: GetRedBlackTreeReadOnlyData<'a>,
{
    fn hypertree_data(&self) -> &[u8] {
        self.data()
    }
}

// Keep the on-chain byte representation while allowing every possible byte
// pattern. A Rust enum is not Pod because discriminants other than 0 and 1 are
// invalid and constructing one from untrusted account bytes is undefined
// behavior.
#[repr(transparent)]
#[derive(Debug, Copy, Clone, PartialEq, Default, Pod, Zeroable)]
pub struct Color(u8);

#[allow(non_upper_case_globals)]
impl Color {
    pub const Black: Self = Self(0);
    pub const Red: Self = Self(1);
}

#[cfg(feature = "certora")]
impl nondet::Nondet for Color {
    fn nondet() -> Self {
        if nondet::nondet::<bool>() {
            Color::Black
        } else {
            Color::Red
        }
    }
}

#[cfg(feature = "certora")]
#[derive(Debug, Default, Copy, Clone, Zeroable)]
#[repr(C)]
/// Node in a RedBlack tree. The first 16 bytes are used for maintaining the
/// RedBlack and BST properties, the rest is the payload.
pub struct RBNode<V> {
    pub left: DataIndex,
    pub right: DataIndex,
    pub parent: DataIndex,
    pub color: Color,

    // Optional enum controlled by the application to identify the type of node.
    // Defaults to zero.
    pub payload_type: u8,

    pub _unused_padding: u16,
    pub value: V,
}
#[cfg(not(feature = "certora"))]
#[derive(Debug, Default, Copy, Clone, Zeroable)]
#[repr(C)]
/// Node in a RedBlack tree. The first 16 bytes are used for maintaining the
/// RedBlack and BST properties, the rest is the payload.
pub struct RBNode<V> {
    pub(crate) left: DataIndex,
    pub(crate) right: DataIndex,
    pub(crate) parent: DataIndex,
    pub(crate) color: Color,

    // Optional enum controlled by the application to identify the type of node.
    // Defaults to zero.
    pub(crate) payload_type: u8,

    pub(crate) _unused_padding: u16,
    pub(crate) value: V,
}
// SAFETY: every field accepts every initialized bit pattern because `V` is
// Pod. `Get` permits any C-layout padding and does not expose it as bytes.
unsafe impl<V: Payload> Get for RBNode<V> {}

impl<V: Payload> Ord for RBNode<V> {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.value).cmp(&(other.value))
    }
}

impl<V: Payload> PartialOrd for RBNode<V> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<V: Payload> PartialEq for RBNode<V> {
    fn eq(&self, other: &Self) -> bool {
        (self.value) == (other.value)
    }
}

impl<V: Payload> Eq for RBNode<V> {}

impl<V: Payload> std::fmt::Display for RBNode<V> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
        write!(fmt, "{}", self.value)
    }
}

impl<V: Payload> RBNode<V> {
    pub fn get_payload_type(&self) -> u8 {
        self.payload_type
    }
    pub fn set_payload_type(&mut self, payload_type: u8) {
        self.payload_type = payload_type;
    }
    pub fn get_mut_value(&mut self) -> &mut V {
        &mut self.value
    }
    pub fn get_value(&self) -> &V {
        &self.value
    }
}

impl<'a, V: Payload> HyperTreeWriteOperations<'a, V> for RedBlackTree<'a, V> {
    fn insert(&mut self, index: DataIndex, value: V) {
        self.insert_with_payload_type::<0>(index, value);
    }

    /// Remove a node by index and rebalance.
    fn remove_by_index(&mut self, index: DataIndex) {
        trace!("TREE remove {index}");

        // Silently fail on removing NIL nodes.
        if index == NIL {
            return;
        }
        if index == self.max_index {
            // Top-of-book fills always remove the cached maximum. Read the
            // node once: a true maximum has no right child, so it is never
            // internal and its predecessor is either the rightmost node of its
            // left subtree or its direct parent.
            let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data, index);
            let (left, right, parent, removed_color) =
                (node.left, node.right, node.parent, node.color);
            if right == NIL {
                if left != NIL {
                    let mut pred = left;
                    loop {
                        let pred_node: &RBNode<V> = get_helper::<RBNode<V>>(self.data, pred);
                        if pred_node.right == NIL {
                            break;
                        }
                        pred = pred_node.right;
                    }
                    self.max_index = pred;
                    // Splice `left` directly in place of `index` and absorb the
                    // lost black (a sole child in a valid RB tree is red).
                    {
                        let left_node: &mut RBNode<V> =
                            get_mut_helper::<RBNode<V>>(self.data, left);
                        left_node.parent = parent;
                        left_node.color = Color::Black;
                    }
                    if parent == NIL {
                        self.root_index = left;
                    } else {
                        let parent_node: &mut RBNode<V> =
                            get_mut_helper::<RBNode<V>>(self.data, parent);
                        if parent_node.right == index {
                            parent_node.right = left;
                        } else {
                            debug_assert_eq!(parent_node.left, index);
                            parent_node.left = left;
                        }
                    }
                    return;
                }
                if parent == NIL {
                    self.root_index = NIL;
                    self.max_index = NIL;
                    return;
                }
                let was_right_child = {
                    let parent_node: &mut RBNode<V> =
                        get_mut_helper::<RBNode<V>>(self.data, parent);
                    if parent_node.right == index {
                        parent_node.right = NIL;
                        true
                    } else {
                        debug_assert_eq!(parent_node.left, index);
                        parent_node.left = NIL;
                        false
                    }
                };
                self.max_index = if was_right_child {
                    parent
                } else {
                    self.get_next_lower_index::<V>(parent)
                };
                if removed_color == Color::Red {
                    return;
                }
                let mut nodes_to_fix: (DataIndex, DataIndex) = (NIL, parent);
                loop {
                    nodes_to_fix = self.remove_fix(nodes_to_fix.0, nodes_to_fix.1);
                    if nodes_to_fix.0 == NIL && nodes_to_fix.1 == NIL {
                        break;
                    }
                }
                return;
            }
            trace!(
                "TREE max {}->{}",
                self.max_index,
                self.get_next_lower_index::<V>(self.max_index)
            );
            self.max_index = self.get_next_lower_index::<V>(self.max_index);
        }

        // For an internal node, transplant the successor directly. Otherwise
        // splice out the node and retain the state needed for repair.
        let (child_index, parent_index, removed_color) = if self.is_internal::<V>(index) {
            self.remove_internal_node(index)
        } else {
            self.update_parent_child::<V>(index)
        };
        if child_index != NIL {
            // A sole child is red in a valid tree and absorbs the lost black.
            self.set_color::<V>(child_index, Color::Black);
            return;
        }
        if removed_color == Color::Red {
            return;
        }

        // Avoid recursion by doing a loop here.
        let mut nodes_to_fix: (DataIndex, DataIndex) = (child_index, parent_index);
        loop {
            nodes_to_fix = self.remove_fix(nodes_to_fix.0, nodes_to_fix.1);
            if nodes_to_fix.0 == NIL && nodes_to_fix.1 == NIL {
                break;
            }
        }
    }
}

impl<'a, V: Payload> RedBlackTree<'a, V> {
    /// Insert a detached node whose payload and payload_type are already
    /// initialized at `index` directly as the new strictly-greater maximum
    /// (or as root if empty). Avoids copying `V` by value (`sol_memcpy_`).
    pub fn insert_at_max_in_place(&mut self, index: DataIndex) {
        trace!("TREE insert_at_max_in_place {index}");
        if self.root_index == NIL {
            self.root_index = index;
            self.max_index = index;
            let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, index);
            node.left = NIL;
            node.right = NIL;
            node.parent = NIL;
            node.color = Color::Black;
            return;
        }
        let old_max_index = self.max_index;
        debug_assert_ne!(old_max_index, NIL);
        let parent_color = {
            let max_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, old_max_index);
            debug_assert_eq!(max_node.right, NIL);
            max_node.right = index;
            max_node.color
        };
        self.max_index = index;
        {
            let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, index);
            node.left = NIL;
            node.right = NIL;
            node.parent = old_max_index;
            node.color = Color::Red;
        }
        if parent_color == Color::Black {
            #[cfg(test)]
            self.verify_rb_tree::<V>();
            return;
        }
        let mut node_to_fix: DataIndex = self.insert_fix_red_parent(index, old_max_index, false);
        while node_to_fix != NIL {
            node_to_fix = self.insert_fix(node_to_fix);
        }
        #[cfg(test)]
        self.verify_rb_tree::<V>()
    }

    /// Insert a detached node whose payload and payload_type are already
    /// initialized at `index`. Avoids copying `V` by value (`sol_memcpy_`).
    pub fn insert_in_place(&mut self, index: DataIndex) {
        trace!("TREE insert_in_place {index}");
        if self.root_index == NIL {
            self.root_index = index;
            self.max_index = index;
            let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, index);
            node.left = NIL;
            node.right = NIL;
            node.parent = NIL;
            node.color = Color::Black;
            return;
        }
        let value = *get_helper::<RBNode<V>>(self.data, index).get_value();
        let old_max_index = self.max_index;
        let append_to_max = old_max_index != NIL && {
            let max_node: &RBNode<V> = get_helper::<RBNode<V>>(self.data, old_max_index);
            if max_node.value.cmp(&value) == Ordering::Less {
                self.max_index = index;
                max_node.right == NIL
            } else {
                false
            }
        };
        let (parent_index, parent_color, is_left) = if append_to_max {
            let max_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, old_max_index);
            max_node.right = index;
            (old_max_index, max_node.color, false)
        } else {
            self.link_new_leaf(&value, index)
        };
        {
            let node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, index);
            node.left = NIL;
            node.right = NIL;
            node.parent = parent_index;
            node.color = Color::Red;
        }
        if parent_color == Color::Black {
            #[cfg(test)]
            self.verify_rb_tree::<V>();
            return;
        }
        let mut node_to_fix: DataIndex = self.insert_fix_red_parent(index, parent_index, is_left);
        while node_to_fix != NIL {
            node_to_fix = self.insert_fix(node_to_fix);
        }
        #[cfg(test)]
        self.verify_rb_tree::<V>()
    }

    /// Append a new strictly-greater maximum directly to `self.max_index.right`
    /// (or as root if the tree is empty). Caller must already have verified
    /// that either `self.root_index == NIL` or `self.max_index != NIL`,
    /// `max_node.right == NIL`, and `max_node.value < value`.
    pub fn insert_at_max_with_payload_type<const PAYLOAD_TYPE: u8>(
        &mut self,
        index: DataIndex,
        value: V,
    ) {
        trace!("TREE insert_at_max {index}");
        if self.root_index == NIL {
            self.root_index = index;
            self.max_index = index;
            *get_mut_helper::<RBNode<V>>(self.data, index) = RBNode {
                left: NIL,
                right: NIL,
                parent: NIL,
                color: Color::Black,
                value,
                payload_type: PAYLOAD_TYPE,
                _unused_padding: 0,
            };
            return;
        }
        let old_max_index = self.max_index;
        debug_assert_ne!(old_max_index, NIL);
        let parent_color = {
            let max_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, old_max_index);
            debug_assert_eq!(max_node.right, NIL);
            debug_assert_eq!(max_node.value.cmp(&value), Ordering::Less);
            max_node.right = index;
            max_node.color
        };
        self.max_index = index;
        *get_mut_helper::<RBNode<V>>(self.data, index) = RBNode {
            left: NIL,
            right: NIL,
            parent: old_max_index,
            color: Color::Red,
            value,
            payload_type: PAYLOAD_TYPE,
            _unused_padding: 0,
        };
        if parent_color == Color::Black {
            #[cfg(test)]
            self.verify_rb_tree::<V>();
            return;
        }
        let mut node_to_fix: DataIndex = self.insert_fix_red_parent(index, old_max_index, false);
        while node_to_fix != NIL {
            node_to_fix = self.insert_fix(node_to_fix);
        }
        #[cfg(test)]
        self.verify_rb_tree::<V>()
    }

    /// Insert and rebalance, initializing the payload tag with the node to
    /// avoid a separate tag write. The index must be detached from every tree.
    pub fn insert_with_payload_type<const PAYLOAD_TYPE: u8>(&mut self, index: DataIndex, value: V) {
        trace!("TREE insert {index}");

        // Case where this is now the root
        if self.root_index == NIL {
            self.root_index = index;
            self.max_index = index;
            let root_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, index);
            let new_node: RBNode<V> = RBNode {
                left: NIL,
                right: NIL,
                parent: NIL,
                color: Color::Black,
                value,
                payload_type: PAYLOAD_TYPE,
                _unused_padding: 0,
            };
            *root_node = new_node;
            return;
        }

        let old_max_index = self.max_index;
        let append_to_max = old_max_index != NIL && {
            let max_node: &RBNode<V> = get_helper::<RBNode<V>>(self.data, old_max_index);
            if max_node.value.cmp(&value) == Ordering::Less {
                // Preserve the cache update even when insertion must descend
                // from the root because the cached maximum is stale.
                self.max_index = index;
                max_node.right == NIL
            } else {
                false
            }
        };
        let (parent_index, parent_color, is_left) = if append_to_max {
            // Legacy trees can have a stale cached maximum with a right
            // subtree. Only append when its right link is empty. Equal keys
            // still take the ordinary insertion path to preserve FIFO.
            let max_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, old_max_index);
            max_node.right = index;
            (old_max_index, max_node.color, false)
        } else {
            self.link_new_leaf(&value, index)
        };
        // Initialize the leaf once its parent is known. Only the payload is
        // needed during descent; no temporary node or later parent write is needed.
        *get_mut_helper::<RBNode<V>>(self.data, index) = RBNode {
            left: NIL,
            right: NIL,
            parent: parent_index,
            color: Color::Red,
            value,
            payload_type: PAYLOAD_TYPE,
            _unused_padding: 0,
        };

        // A black parent needs no rebalancing; skip the first insert_fix call
        // and its redundant node reads.
        if parent_color == Color::Black {
            #[cfg(test)]
            self.verify_rb_tree::<V>();
            return;
        }

        // Avoid recursion by doing a loop here.
        let mut node_to_fix: DataIndex = self.insert_fix_red_parent(index, parent_index, is_left);
        while node_to_fix != NIL {
            node_to_fix = self.insert_fix(node_to_fix);
        }

        #[cfg(test)]
        self.verify_rb_tree::<V>()
    }

    /// Creates a new RedBlackTree. Does not mutate data yet. Assumes the actual
    /// data in data is already well formed as a red black tree.
    pub fn new(data: &'a mut [u8], root_index: DataIndex, max_index: DataIndex) -> Self {
        RedBlackTree::<V> {
            root_index,
            data,
            phantom: std::marker::PhantomData,
            max_index,
        }
    }

    #[cfg(test)]
    fn remove_by_value(&mut self, value: &V) {
        let index: DataIndex = self.lookup_index(value);
        if index == NIL {
            return;
        }
        self.remove_by_index(index);
    }

    // Only publicly visible for formal verification.
    #[cfg(feature = "certora")]
    pub fn certora_remove_fix(
        &mut self,
        current_index: DataIndex,
        parent_index: DataIndex,
    ) -> (DataIndex, DataIndex) {
        self.remove_fix(current_index, parent_index)
    }

    #[cfg(feature = "certora")]
    pub fn certora_remove_internal_node(
        &mut self,
        index: DataIndex,
    ) -> (DataIndex, DataIndex, Color) {
        self.remove_internal_node(index)
    }

    /// Replace an internal node with its successor without first linking the
    /// removed node into the successor's old position. Payload addresses and
    /// the removed slot's final metadata match swap followed by splice.
    fn remove_internal_node(&mut self, index: DataIndex) -> (DataIndex, DataIndex, Color) {
        let node: &RBNode<V> = get_helper::<RBNode<V>>(self.data, index);
        let (parent, left, right, color) = (node.parent, node.left, node.right, node.color);
        debug_assert_ne!(left, NIL);
        debug_assert_ne!(right, NIL);

        let mut successor_index = right;
        let (successor_parent, child, removed_color) = loop {
            let successor: &RBNode<V> = get_helper::<RBNode<V>>(self.data, successor_index);
            if successor.left == NIL {
                break (successor.parent, successor.right, successor.color);
            }
            successor_index = successor.left;
        };
        let repair_parent = if successor_parent == index {
            successor_index
        } else {
            let old_parent: &mut RBNode<V> =
                get_mut_helper::<RBNode<V>>(self.data, successor_parent);
            debug_assert_eq!(old_parent.left, successor_index);
            old_parent.left = child;
            self.set_parent_index::<V>(right, successor_index);
            successor_parent
        };
        self.set_parent_index::<V>(child, repair_parent);
        self.set_parent_index::<V>(left, successor_index);
        {
            let successor: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, successor_index);
            successor.parent = parent;
            successor.left = left;
            successor.right = if successor_parent == index {
                child
            } else {
                right
            };
            successor.color = color;
        }
        if parent == NIL {
            self.root_index = successor_index;
        } else {
            let parent_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, parent);
            if parent_node.left == index {
                parent_node.left = successor_index;
            } else {
                debug_assert_eq!(parent_node.right, index);
                parent_node.right = successor_index;
            }
        }
        {
            let removed: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, index);
            removed.parent = repair_parent;
            removed.left = NIL;
            removed.right = child;
            removed.color = removed_color;
        }
        (child, repair_parent, removed_color)
    }

    /// Rotate a child and then its parent in opposite directions. The middle
    /// node becomes the subtree root; write the final links directly instead
    /// of connecting it to the old root only to detach it again.
    fn rotate_double<const PARENT_IS_LEFT: bool>(
        &mut self,
        index: DataIndex,
        middle_color: Color,
        left_color: Color,
        right_color: Color,
    ) {
        let root: &RBNode<V> = get_helper::<RBNode<V>>(self.data, index);
        let above_index: DataIndex = root.parent;
        let parent_index: DataIndex = if PARENT_IS_LEFT {
            root.left
        } else {
            root.right
        };
        let parent: &RBNode<V> = get_helper::<RBNode<V>>(self.data, parent_index);
        let middle_index: DataIndex = if PARENT_IS_LEFT {
            parent.right
        } else {
            parent.left
        };
        let (left_index, right_index) = if PARENT_IS_LEFT {
            (parent_index, index)
        } else {
            (index, parent_index)
        };

        let (left_child, right_child) = {
            let middle: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, middle_index);
            let children = (middle.left, middle.right);
            middle.color = middle_color;
            middle.parent = above_index;
            middle.left = left_index;
            middle.right = right_index;
            children
        };
        {
            let left: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, left_index);
            left.color = left_color;
            left.parent = middle_index;
            left.right = left_child;
        }
        {
            let right: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, right_index);
            right.color = right_color;
            right.parent = middle_index;
            right.left = right_child;
        }
        self.set_parent_index::<V>(left_child, left_index);
        self.set_parent_index::<V>(right_child, right_index);

        if above_index == NIL {
            self.root_index = middle_index;
        } else {
            let above: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, above_index);
            if above.left == index {
                above.left = middle_index;
            } else {
                debug_assert_eq!(above.right, index);
                above.right = middle_index;
            }
        }
    }

    /// Left-rotate `index` (`G`) and recolor both `G` and its promoted right
    /// child `P` in the same node borrows, avoiding separate `set_color` passes.
    fn rotate_left_colored(&mut self, index: DataIndex, g_color: Color, p_color: Color) {
        let g_index: DataIndex = index;
        let g_node: &RBNode<V> = get_helper::<RBNode<V>>(self.data, g_index);
        let (p_index, gg_index): (DataIndex, DataIndex) = (g_node.right, g_node.parent);

        let y_index: DataIndex = {
            let p_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, p_index);
            let y_index: DataIndex = p_node.left;
            p_node.parent = gg_index;
            p_node.left = g_index;
            p_node.color = p_color;
            y_index
        };

        self.set_parent_index::<V>(y_index, g_index);

        {
            let g_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, g_index);
            g_node.parent = p_index;
            g_node.right = y_index;
            g_node.color = g_color;
        }

        if gg_index == NIL {
            self.root_index = p_index;
        } else {
            let gg_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, gg_index);
            if gg_node.left == g_index {
                gg_node.left = p_index;
            } else {
                debug_assert_eq!(gg_node.right, g_index);
                gg_node.right = p_index;
            }
        }
    }

    /// Right-rotate `index` (`G`) and recolor both `G` and its promoted left
    /// child `P` in the same node borrows, avoiding separate `set_color` passes.
    fn rotate_right_colored(&mut self, index: DataIndex, g_color: Color, p_color: Color) {
        let g_index: DataIndex = index;
        let g_node: &RBNode<V> = get_helper::<RBNode<V>>(self.data, g_index);
        let (p_index, gg_index): (DataIndex, DataIndex) = (g_node.left, g_node.parent);

        let y_index: DataIndex = {
            let p_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, p_index);
            let y_index: DataIndex = p_node.right;
            p_node.parent = gg_index;
            p_node.right = g_index;
            p_node.color = p_color;
            y_index
        };

        self.set_parent_index::<V>(y_index, g_index);

        {
            let g_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, g_index);
            g_node.parent = p_index;
            g_node.left = y_index;
            g_node.color = g_color;
        }

        if gg_index == NIL {
            self.root_index = p_index;
        } else {
            let gg_node: &mut RBNode<V> = get_mut_helper::<RBNode<V>>(self.data, gg_index);
            if gg_node.left == g_index {
                gg_node.left = p_index;
            } else {
                debug_assert_eq!(gg_node.right, g_index);
                gg_node.right = p_index;
            }
        }
    }

    fn remove_fix(
        &mut self,
        current_index: DataIndex,
        parent_index: DataIndex,
    ) -> (DataIndex, DataIndex) {
        // Current is double black. It could be NIL if we just deleted a leaf,
        // so we need the parent to know where in the tree we are.

        // If we get to the root, then we are done.
        if self.root_index == current_index {
            return (NIL, NIL);
        }

        // The parent is already known. Read its links once to get both the
        // sibling and its side, instead of following the sibling's parent
        // link again when choosing a rotation.
        let parent: &RBNode<V> = get_helper::<RBNode<V>>(self.data, parent_index);
        let sibling_is_left: bool = parent.left != current_index;
        let sibling_index: DataIndex = if sibling_is_left {
            parent.left
        } else {
            parent.right
        };
        let parent_color: Color = parent.color;
        let (sibling_color, sibling_left_child_index, sibling_right_child_index) =
            if sibling_index == NIL {
                (Color::Black, NIL, NIL)
            } else {
                let sibling: &RBNode<V> = get_helper::<RBNode<V>>(self.data, sibling_index);
                (sibling.color, sibling.left, sibling.right)
            };

        // A red sibling is rotated first. Its children's colors do not affect
        // this step; the next iteration handles the new black sibling.
        if sibling_color == Color::Red {
            if sibling_is_left {
                self.rotate_right_colored(parent_index, Color::Red, Color::Black);
            } else {
                self.rotate_left_colored(parent_index, Color::Red, Color::Black);
            }
            return (current_index, parent_index);
        }

        // Check the outer child first: if it is red, one rotation finishes
        // the repair regardless of the inner child's color. Only inspect the
        // inner child when the outer child is black.
        if sibling_is_left {
            if self.get_color::<V>(sibling_left_child_index) == Color::Red {
                self.set_color::<V>(sibling_left_child_index, Color::Black);
                self.rotate_right_colored(parent_index, Color::Black, parent_color);
                return (NIL, NIL);
            }
            if self.get_color::<V>(sibling_right_child_index) == Color::Red {
                self.rotate_double::<true>(parent_index, parent_color, Color::Black, Color::Black);
                return (NIL, NIL);
            }
        } else {
            if self.get_color::<V>(sibling_right_child_index) == Color::Red {
                self.set_color::<V>(sibling_right_child_index, Color::Black);
                self.rotate_left_colored(parent_index, Color::Black, parent_color);
                return (NIL, NIL);
            }
            if self.get_color::<V>(sibling_left_child_index) == Color::Red {
                self.rotate_double::<false>(parent_index, parent_color, Color::Black, Color::Black);
                return (NIL, NIL);
            }
        }

        // Sibling and both children are black. Recolor the sibling, then
        // either absorb the extra black at a red parent or propagate it up.
        self.set_color::<V>(sibling_index, Color::Red);
        if parent_color == Color::Black {
            (parent_index, self.get_parent_index::<V>(parent_index))
        } else {
            self.set_color::<V>(parent_index, Color::Black);
            (NIL, NIL)
        }
    }

    /// Link the new leaf from its parent and return `(parent_index, parent_color, is_left)`.
    /// The caller initializes the leaf before running insertion repair.
    fn link_new_leaf(&mut self, value: &V, new_node_index: DataIndex) -> (DataIndex, Color, bool) {
        let mut current_parent: &RBNode<V> = get_helper::<RBNode<V>>(self.data, self.root_index);
        let mut current_parent_index: DataIndex = self.root_index;

        // One comparison and one selected child per level, including the
        // final leaf. Equal values still go left to preserve FIFO.
        let insert_on_right: bool = loop {
            let right = *value > current_parent.value;
            let child = if right {
                current_parent.right
            } else {
                current_parent.left
            };
            if child == NIL {
                break right;
            }
            current_parent = get_helper::<RBNode<V>>(self.data, child);
            current_parent_index = child;
        };
        let parent_node: &mut RBNode<V> =
            get_mut_helper::<RBNode<V>>(self.data, current_parent_index);
        if insert_on_right {
            parent_node.right = new_node_index;
        } else {
            parent_node.left = new_node_index;
        }

        (current_parent_index, parent_node.color, !insert_on_right)
    }

    // Only publicly visible for formal verification.
    #[cfg(feature = "certora")]
    pub fn certora_insert_fix(&mut self, index_to_fix: DataIndex) -> DataIndex {
        self.insert_fix(index_to_fix)
    }

    /// Repair a red node whose parent is already known to be red and whose
    /// side (`current_is_left`) is known, avoiding redundant node reads.
    #[inline(always)]
    fn insert_fix_red_parent(
        &mut self,
        _index_to_fix: DataIndex,
        parent_index: DataIndex,
        current_is_left: bool,
    ) -> DataIndex {
        let grandparent_index: DataIndex = self.get_parent_index::<V>(parent_index);
        if grandparent_index == NIL {
            self.set_color::<V>(parent_index, Color::Black);
            return NIL;
        }
        let grandparent: &RBNode<V> = get_helper::<RBNode<V>>(self.data, grandparent_index);
        let parent_is_left: bool = grandparent.left == parent_index;
        let grandparent_color: Color = grandparent.color;
        let uncle_index: DataIndex = if parent_is_left {
            grandparent.right
        } else {
            grandparent.left
        };
        if self.get_color::<V>(uncle_index) == Color::Red {
            self.set_color::<V>(parent_index, Color::Black);
            self.set_color::<V>(uncle_index, Color::Black);
            self.set_color::<V>(grandparent_index, Color::Red);
            return grandparent_index;
        }
        if parent_is_left {
            if current_is_left {
                self.rotate_right_colored(grandparent_index, Color::Red, grandparent_color);
            } else {
                self.rotate_double::<true>(
                    grandparent_index,
                    grandparent_color,
                    Color::Red,
                    Color::Red,
                );
            }
        } else if current_is_left {
            self.rotate_double::<false>(
                grandparent_index,
                grandparent_color,
                Color::Red,
                Color::Red,
            );
        } else {
            self.rotate_left_colored(grandparent_index, Color::Red, grandparent_color);
        }
        NIL
    }

    #[inline(always)]
    fn insert_fix(&mut self, index_to_fix: DataIndex) -> DataIndex {
        if self.root_index == index_to_fix {
            self.set_color::<V>(index_to_fix, Color::Black);
            return NIL;
        }

        // Check the color of the parent. If it is black, then nothing left to do.
        let parent_index: DataIndex = self.get_parent_index::<V>(index_to_fix);
        let (parent_color, grandparent_index, current_is_left) = if parent_index == NIL {
            (Color::Black, NIL, false)
        } else {
            let parent: &RBNode<V> = get_helper::<RBNode<V>>(self.data, parent_index);
            (parent.color, parent.parent, parent.left == index_to_fix)
        };

        if parent_color == Color::Black {
            return NIL;
        }

        if grandparent_index == NIL {
            self.set_color::<V>(parent_index, Color::Black);
            return NIL;
        }

        // 5 possibilities  https://www.geeksforgeeks.org/insertion-in-red-black-tree/#
        // 1. Uncle is red
        // 2. Uncle is black LL
        // 3. Uncle is black LR
        // 4. Uncle is black RR
        // 5. Uncle is black RL
        // The same comparison identifies the uncle and the rotation direction.
        // Keep the grandparent's fields together instead of walking back to it
        // through the parent again after checking the uncle's color.
        let grandparent: &RBNode<V> = get_helper::<RBNode<V>>(self.data, grandparent_index);
        let parent_is_left: bool = grandparent.left == parent_index;
        let grandparent_color: Color = grandparent.color;
        let uncle_index: DataIndex = if parent_is_left {
            grandparent.right
        } else {
            grandparent.left
        };
        let uncle_color: Color = self.get_color::<V>(uncle_index);

        trace!("FIX uncle index={uncle_index} color={uncle_color:?}");

        // Case I: Uncle is red
        if uncle_color == Color::Red {
            self.set_color::<V>(parent_index, Color::Black);
            self.set_color::<V>(uncle_index, Color::Black);
            self.set_color::<V>(grandparent_index, Color::Red);

            return grandparent_index;
        }

        trace!("FIX G=[{grandparent_index}:{grandparent_color:?}] P=[{parent_index}:{parent_color:?}] Pi={parent_is_left} Ci={current_is_left}");

        // Repair starts at a new red leaf or at a grandparent just recolored
        // red by the uncle case. Its color does not need another read.
        debug_assert_eq!(self.get_color::<V>(index_to_fix), Color::Red);
        if parent_is_left {
            if current_is_left {
                // Uncle is black, left left.
                self.rotate_right_colored(grandparent_index, parent_color, grandparent_color);
            } else {
                // Uncle is black, left right.
                self.rotate_double::<true>(
                    grandparent_index,
                    grandparent_color,
                    parent_color,
                    Color::Red,
                );
            }
        } else if current_is_left {
            // Uncle is black, right left.
            self.rotate_double::<false>(
                grandparent_index,
                grandparent_color,
                Color::Red,
                parent_color,
            );
        } else {
            // Uncle is black, right right.
            self.rotate_left_colored(grandparent_index, parent_color, grandparent_color);
        }
        NIL
    }
}

// Iterator that gives the RBNode information is only needed for testing.
// External users should use the HyperTreeValueIteratorTrait.
#[cfg(any(test, feature = "fuzz", feature = "trace"))]
pub struct RedBlackTreeReadOnlyIterator<'a, T: HyperTreeReadOperations<'a>, V: Payload> {
    tree: &'a T,
    index: DataIndex,

    phantom: std::marker::PhantomData<&'a V>,
}

#[cfg(any(test, feature = "fuzz", feature = "trace"))]
impl<'a, T: HyperTreeReadOperations<'a> + GetRedBlackTreeReadOnlyData<'a>, V: Payload> Iterator
    for RedBlackTreeReadOnlyIterator<'a, T, V>
{
    type Item = (DataIndex, &'a RBNode<V>);

    fn next(&mut self) -> Option<Self::Item> {
        let index: DataIndex = self.index;
        let next_index: DataIndex = self.tree.get_next_lower_index::<V>(self.index);
        if index == NIL {
            None
        } else {
            let result: &RBNode<V> = get_helper::<RBNode<V>>(self.tree.data(), index);
            self.index = next_index;
            Some((index, result))
        }
    }
}

// No IterMut because changing keys could break red-black properties.

#[cfg(test)]
pub(crate) mod test {
    use std::fmt::Display;

    use super::*;
    use crate::HyperTreeValueIteratorTrait;
    use static_assertions::assert_not_impl_any;

    assert_not_impl_any!(RBNode<u64>: Pod);

    #[test]
    fn test_color_default() {
        assert_eq!(Color::default(), Color::Black);
        assert_eq!(Color::zeroed(), Color::Black);
    }

    #[derive(Copy, Clone, Pod, Zeroable, Debug)]
    #[repr(C)]
    pub(crate) struct TestOrderBid {
        order_id: u64,
        padding: [u8; 128],
    }

    impl Ord for TestOrderBid {
        fn cmp(&self, other: &Self) -> Ordering {
            (self.order_id).cmp(&(other.order_id))
        }
    }

    impl PartialOrd for TestOrderBid {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }

    impl PartialEq for TestOrderBid {
        fn eq(&self, other: &Self) -> bool {
            (self.order_id) == (other.order_id)
        }
    }

    impl Eq for TestOrderBid {}

    impl Display for TestOrderBid {
        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            write!(f, "{}", self.order_id)
        }
    }

    impl TestOrderBid {
        pub(crate) fn new(order_id: u64) -> Self {
            TestOrderBid {
                order_id,
                padding: [0; 128],
            }
        }
        pub(crate) fn order_id(&self) -> u64 {
            self.order_id
        }
    }

    #[derive(Copy, Clone, Pod, Zeroable, Debug)]
    #[repr(C)]
    pub(crate) struct TestOrderAsk {
        order_id: u64,
        padding: [u8; 128],
    }

    impl Ord for TestOrderAsk {
        fn cmp(&self, other: &Self) -> Ordering {
            other.order_id.cmp(&self.order_id)
        }
    }

    impl PartialOrd for TestOrderAsk {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }

    impl PartialEq for TestOrderAsk {
        fn eq(&self, other: &Self) -> bool {
            (self.order_id) == (other.order_id)
        }
    }

    impl Eq for TestOrderAsk {}

    impl Display for TestOrderAsk {
        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            write!(f, "{}", self.order_id)
        }
    }

    impl TestOrderAsk {
        pub(crate) fn new(order_id: u64) -> Self {
            TestOrderAsk {
                order_id,
                padding: [0; 128],
            }
        }
    }

    // Blocks are
    // Left: DataIndex
    // Right: DataIndex
    // Parent: DataIndex
    // Color: DataIndex
    // TestOrder: 8 + 128
    // 8 + 8 + 8 + 8 + 8 + 128 = 168
    pub(crate) const TEST_BLOCK_WIDTH: DataIndex = 168;

    #[test]
    fn test_insert_basic() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);

        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrderBid::new(1111));
        tree.insert(TEST_BLOCK_WIDTH, TestOrderBid::new(1234));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrderBid::new(1000));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrderBid::new(2000));
        tree.insert(TEST_BLOCK_WIDTH * 4, TestOrderBid::new(3000));
        tree.insert(TEST_BLOCK_WIDTH * 5, TestOrderBid::new(4000));
        tree.insert(TEST_BLOCK_WIDTH * 6, TestOrderBid::new(5000));
        tree.insert(TEST_BLOCK_WIDTH * 7, TestOrderBid::new(6000));
    }

    #[test]
    fn test_insert_preserves_stale_max_right_subtree() {
        let values = [40, 20, 60, 10, 30, 50, 70];
        // Cover a cached root with a multi-node right subtree and cached
        // non-root nodes. The new value can be below the actual maximum.
        for cached_slot in [0, 1, 2] {
            for new_value in [65, 80] {
                let mut data = [0_u8; 4096];
                let mut tree = RedBlackTree::<TestOrderBid>::new(&mut data, NIL, NIL);
                for (slot, value) in values.iter().enumerate() {
                    tree.insert(
                        slot as DataIndex * TEST_BLOCK_WIDTH,
                        TestOrderBid::new(*value),
                    );
                }
                let cached_index = cached_slot * TEST_BLOCK_WIDTH;
                assert_ne!(tree.get_right_index::<TestOrderBid>(cached_index), NIL);
                tree.max_index = cached_index;

                let inserted_index = values.len() as DataIndex * TEST_BLOCK_WIDTH;
                tree.insert(inserted_index, TestOrderBid::new(new_value));
                // This is the legacy cache-update behavior, including when
                // the cache does not identify the actual greatest value.
                assert_eq!(tree.max_index, inserted_index);
                assert_eq!(
                    tree.get_parent_index::<TestOrderBid>(inserted_index),
                    6 * TEST_BLOCK_WIDTH
                );

                // Traverse links from the root rather than the stale cache.
                // Every old payload and the new node must remain reachable,
                // with consistent parent links and no duplicated children.
                let mut pending = vec![(tree.root_index, NIL)];
                let mut seen = std::collections::BTreeSet::new();
                while let Some((index, parent)) = pending.pop() {
                    assert!(seen.insert(index));
                    let node = get_helper::<RBNode<TestOrderBid>>(tree.data, index);
                    assert_eq!(node.parent, parent);
                    let slot = (index / TEST_BLOCK_WIDTH) as usize;
                    let expected = if slot == values.len() {
                        new_value
                    } else {
                        values[slot]
                    };
                    assert_eq!(node.value.order_id, expected);
                    for child in [node.left, node.right] {
                        if child != NIL {
                            pending.push((child, index));
                        }
                    }
                }
                assert_eq!(seen.len(), values.len() + 1);
                tree.verify_rb_tree::<TestOrderBid>();
            }
        }
    }

    fn init_simple_tree(data: &mut [u8]) -> RedBlackTree<TestOrderBid> {
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(data, NIL, NIL);

        for i in 1..12 {
            tree.insert(TEST_BLOCK_WIDTH * i, TestOrderBid::new((i * 1_000).into()));
        }
        tree
    }

    #[test]
    fn test_validate_rejects_cycles_and_invalid_colors() {
        let mut data = [0_u8; 4096];
        let (root, max) = {
            let tree = init_simple_tree(&mut data);
            (tree.get_root_index(), tree.get_max_index())
        };
        assert!(validate_red_black_tree::<TestOrderBid>(&data, root, max).is_ok());

        let original = get_helper::<RBNode<TestOrderBid>>(&data, root).left;
        get_mut_helper::<RBNode<TestOrderBid>>(&mut data, root).left = root;
        assert!(validate_red_black_tree::<TestOrderBid>(&data, root, max).is_err());

        let root_node = get_mut_helper::<RBNode<TestOrderBid>>(&mut data, root);
        root_node.left = original;
        root_node.color = Color(2);
        assert!(validate_red_black_tree::<TestOrderBid>(&data, root, max).is_err());
    }

    #[test]
    fn test_validate_rejects_false_ordering_and_cached_maximum() {
        let mut data = [0_u8; 4096];
        let (root, max) = {
            let tree = init_simple_tree(&mut data);
            (tree.get_root_index(), tree.get_max_index())
        };

        let non_maximum: DataIndex = get_helper::<RBNode<TestOrderBid>>(&data, root).left;
        assert!(validate_red_black_tree::<TestOrderBid>(&data, root, non_maximum).is_err());

        let left_index: DataIndex = get_helper::<RBNode<TestOrderBid>>(&data, root).left;
        let root_value: TestOrderBid = get_helper::<RBNode<TestOrderBid>>(&data, root).value;
        get_mut_helper::<RBNode<TestOrderBid>>(&mut data, left_index).value =
            TestOrderBid::new(root_value.order_id + 1);
        assert!(validate_red_black_tree::<TestOrderBid>(&data, root, max).is_err());
    }

    #[test]
    fn test_validate_equal_keys_after_rotations_and_removals() {
        for values in [vec![2; 12], vec![3, 2, 2, 1, 2, 3, 1, 4, 4, 2]] {
            let mut data = [0_u8; 4096];
            let mut tree = RedBlackTree::<TestOrderBid>::new(&mut data, NIL, NIL);
            for (slot, &value) in values.iter().enumerate() {
                tree.insert(
                    (slot as u32 + 1) * TEST_BLOCK_WIDTH,
                    TestOrderBid::new(value),
                );
                assert_eq!(
                    validate_red_black_tree::<TestOrderBid>(
                        tree.data,
                        tree.root_index,
                        tree.max_index
                    ),
                    Ok(())
                );
            }
            let mut expected = values.clone();
            expected.sort_unstable_by(|a, b| b.cmp(a));
            assert_eq!(
                tree.iter::<TestOrderBid>()
                    .map(|(_, value)| value.order_id)
                    .collect::<Vec<_>>(),
                expected
            );
            for slot in (0..values.len())
                .step_by(2)
                .chain((1..values.len()).step_by(2))
            {
                tree.remove_by_index((slot as u32 + 1) * TEST_BLOCK_WIDTH);
                assert_eq!(
                    validate_red_black_tree::<TestOrderBid>(
                        tree.data,
                        tree.root_index,
                        tree.max_index
                    ),
                    Ok(())
                );
            }
        }
    }

    #[test]
    fn test_validate_rejects_red_roots() {
        for values in [vec![2], vec![4, 2, 6, 1, 3, 5, 7]] {
            let mut data = [0_u8; 4096];
            let (root, max) = {
                let mut tree = RedBlackTree::<TestOrderBid>::new(&mut data, NIL, NIL);
                for (slot, value) in values.into_iter().enumerate() {
                    tree.insert(
                        (slot as u32 + 1) * TEST_BLOCK_WIDTH,
                        TestOrderBid::new(value),
                    );
                }
                (tree.root_index, tree.max_index)
            };
            assert_eq!(
                validate_red_black_tree::<TestOrderBid>(&data, root, max),
                Ok(())
            );
            get_mut_helper::<RBNode<TestOrderBid>>(&mut data, root).color = Color::Red;
            for cached_max in [max, NIL] {
                assert!(validate_red_black_tree::<TestOrderBid>(&data, root, cached_max).is_err());
            }
        }
    }

    #[test]
    fn test_pretty_print() {
        let mut data: [u8; 100000] = [0; 100000];
        let tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        tree.pretty_print::<TestOrderBid>();
    }

    #[test]
    fn test_debug_print() {
        let mut data: [u8; 100000] = [0; 100000];
        let tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        tree.debug_print::<TestOrderBid>();
    }

    #[test]
    fn test_insert_fix() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);

        // Should go left and right through the tree
        tree.insert(
            TEST_BLOCK_WIDTH * 32,
            TestOrderBid::new((15_900).try_into().unwrap()),
        );
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_remove_fix() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);

        for i in 1..12 {
            tree.remove_by_value(&TestOrderBid::new(i * 1_000));
        }
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_internal_removal_matches_swap_then_splice() {
        let values = [8, 4, 12, 2, 6, 10, 14, 1, 3, 5, 7, 11, 9, 15, 13];
        for count in 3..=values.len() {
            let mut initial_data = [0_u8; 4096];
            let (root, max) = {
                let mut tree = RedBlackTree::<TestOrderBid>::new(&mut initial_data, NIL, NIL);
                for (slot, value) in values[..count].iter().enumerate() {
                    let mut order = TestOrderBid::new(*value);
                    order.padding.fill(slot as u8);
                    tree.insert(slot as DataIndex * TEST_BLOCK_WIDTH, order);
                }
                (tree.root_index, tree.max_index)
            };
            for slot in 0..count {
                let index = slot as DataIndex * TEST_BLOCK_WIDTH;
                let mut reference_data = initial_data;
                let mut actual_data = initial_data;
                let mut reference =
                    RedBlackTree::<TestOrderBid>::new(&mut reference_data, root, max);
                let mut actual = RedBlackTree::<TestOrderBid>::new(&mut actual_data, root, max);
                if !reference.is_internal::<TestOrderBid>(index) {
                    continue;
                }

                let successor = reference.get_next_higher_index::<TestOrderBid>(index);
                reference.swap_node_with_successor::<TestOrderBid>(index, successor);
                let (child, parent, color) = reference.update_parent_child::<TestOrderBid>(index);
                if child != NIL {
                    reference.set_color::<TestOrderBid>(child, Color::Black);
                } else if color == Color::Black {
                    let mut repair = (child, parent);
                    while repair != (NIL, NIL) {
                        repair = reference.remove_fix(repair.0, repair.1);
                    }
                }

                actual.remove_by_index(index);
                assert_eq!(actual.root_index, reference.root_index);
                assert_eq!(actual.max_index, reference.max_index);
                // Include the removed slot, all payloads, and unused bytes.
                assert_eq!(actual.data, reference.data);
                actual.verify_rb_tree::<TestOrderBid>();
            }
        }
    }

    #[test]
    fn test_double_rotation_matches_two_single_rotations() {
        let values = [8, 4, 12, 2, 6, 10, 14, 1, 3, 5, 7, 9, 11, 13, 15];
        for count in 3..=values.len() {
            let mut initial_data = [0_u8; 4096];
            let (root, max) = {
                let mut tree = RedBlackTree::<TestOrderBid>::new(&mut initial_data, NIL, NIL);
                for (slot, value) in values[..count].iter().enumerate() {
                    tree.insert(
                        slot as DataIndex * TEST_BLOCK_WIDTH,
                        TestOrderBid::new(*value),
                    );
                }
                (tree.root_index, tree.max_index)
            };
            for slot in 0..count {
                for (parent_is_left, colors) in [false, true]
                    .into_iter()
                    .flat_map(|direction| (0..8).map(move |colors| (direction, colors)))
                {
                    let index = slot as DataIndex * TEST_BLOCK_WIDTH;
                    let mut reference_data = initial_data;
                    let mut actual_data = initial_data;
                    let mut reference =
                        RedBlackTree::<TestOrderBid>::new(&mut reference_data, root, max);
                    let mut actual = RedBlackTree::<TestOrderBid>::new(&mut actual_data, root, max);
                    let parent = if parent_is_left {
                        reference.get_left_index::<TestOrderBid>(index)
                    } else {
                        reference.get_right_index::<TestOrderBid>(index)
                    };
                    let middle = if parent_is_left {
                        reference.get_right_index::<TestOrderBid>(parent)
                    } else {
                        reference.get_left_index::<TestOrderBid>(parent)
                    };
                    if middle == NIL {
                        continue;
                    }

                    if parent_is_left {
                        reference.rotate_left::<TestOrderBid>(parent);
                        reference.rotate_right::<TestOrderBid>(index);
                    } else {
                        reference.rotate_right::<TestOrderBid>(parent);
                        reference.rotate_left::<TestOrderBid>(index);
                    }
                    let color = |bit| {
                        if colors & (1 << bit) == 0 {
                            Color::Black
                        } else {
                            Color::Red
                        }
                    };
                    let (middle_color, left_color, right_color) = (color(0), color(1), color(2));
                    let (left, right) = if parent_is_left {
                        (parent, index)
                    } else {
                        (index, parent)
                    };
                    reference.set_color::<TestOrderBid>(middle, middle_color);
                    reference.set_color::<TestOrderBid>(left, left_color);
                    reference.set_color::<TestOrderBid>(right, right_color);
                    if parent_is_left {
                        actual.rotate_double::<true>(index, middle_color, left_color, right_color);
                    } else {
                        actual.rotate_double::<false>(index, middle_color, left_color, right_color);
                    }
                    assert_eq!(actual.root_index, reference.root_index);
                    assert_eq!(actual.max_index, reference.max_index);
                    assert_eq!(actual.data, reference.data);
                }
            }
        }
    }

    #[test]
    fn test_adjacent_swap_preserves_payloads_and_is_reversible() {
        let values = [8, 4, 12, 2, 6, 10, 14, 1, 3, 5, 7, 9, 11, 13, 15];
        for count in 2..=values.len() {
            let mut data = [0_u8; 4096];
            let mut tree = RedBlackTree::<TestOrderBid>::new(&mut data, NIL, NIL);
            for (slot, value) in values[..count].iter().enumerate() {
                let mut order = TestOrderBid::new(*value);
                order.padding.fill(slot as u8);
                tree.insert(slot as DataIndex * TEST_BLOCK_WIDTH, order);
            }

            // Include root and internal swaps, and right children with their
            // own left subtree (also covered by the Certora helper contract).
            for slot in 0..count {
                let index = slot as DataIndex * TEST_BLOCK_WIDTH;
                let right = tree.get_right_index::<TestOrderBid>(index);
                if right == NIL {
                    continue;
                }
                let before = tree.data.to_vec();
                let root = tree.root_index;
                let color = tree.get_color::<TestOrderBid>(index);
                let right_color = tree.get_color::<TestOrderBid>(right);
                tree.swap_node_with_successor::<TestOrderBid>(index, right);

                assert_eq!(tree.get_parent_index::<TestOrderBid>(index), right);
                assert_eq!(tree.get_right_index::<TestOrderBid>(right), index);
                assert_eq!(tree.get_color::<TestOrderBid>(index), right_color);
                assert_eq!(tree.get_color::<TestOrderBid>(right), color);
                for (value_slot, value) in values[..count].iter().enumerate() {
                    let node = get_helper::<RBNode<TestOrderBid>>(
                        tree.data,
                        value_slot as DataIndex * TEST_BLOCK_WIDTH,
                    );
                    assert_eq!(node.value.order_id, *value);
                    assert_eq!(node.value.padding, [value_slot as u8; 128]);
                }

                tree.swap_node_with_successor::<TestOrderBid>(right, index);
                assert_eq!(tree.root_index, root);
                assert_eq!(tree.data, before.as_slice());
                tree.verify_rb_tree::<TestOrderBid>();
            }
        }
    }

    #[test]
    fn test_remove_fix_internal_successor_is_left() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        tree.remove_by_value(&TestOrderBid::new(7 * 1_000));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_remove_fix_internal_right_right_parent_red() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        tree.remove_by_value(&TestOrderBid::new(6 * 1_000));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_remove_fix_internal_successor_is_right_child() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        tree.remove_by_value(&TestOrderBid::new(2 * 1_000));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_remove_only_has_right_after_swap() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        tree.remove_by_value(&TestOrderBid::new(5 * 1_000));
        tree.remove_by_value(&TestOrderBid::new(4 * 1_000));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_remove_only_has_left_after_swap() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        tree.remove_by_value(&TestOrderBid::new(11 * 1_000));
        tree.remove_by_value(&TestOrderBid::new(10 * 1_000));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_internal_remove() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);

        for i in 4..8 {
            tree.remove_by_value(&TestOrderBid::new(i * 1_000));
            tree.verify_rb_tree::<TestOrderBid>();
        }
    }

    #[test]
    fn test_rotate_right() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);

        for i in 1..12 {
            tree.insert(
                TEST_BLOCK_WIDTH * i,
                TestOrderBid::new(((12 - i) * 1_000).into()),
            );
        }
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_remove_nil() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        // Does not exist in the tree. Should fail silently.
        tree.remove_by_value(&TestOrderBid::new(99999));
        tree.remove_by_value(&TestOrderBid::new(1));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_max() {
        let mut data: [u8; 100000] = [0; 100000];
        let tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        assert_eq!(
            tree.get_max_index(),
            tree.lookup_max_index::<TestOrderBid>()
        );
        assert_eq!(tree.get_max_index(), TEST_BLOCK_WIDTH * 11);
    }

    #[test]
    fn test_insert_right_left() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);
        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrderBid::new(100));
        tree.insert(TEST_BLOCK_WIDTH, TestOrderBid::new(200));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrderBid::new(300));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrderBid::new(150));
        tree.insert(TEST_BLOCK_WIDTH * 4, TestOrderBid::new(125));
    }

    #[test]
    fn test_remove_left_left() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);
        tree.insert(TEST_BLOCK_WIDTH * 4, TestOrderBid::new(40));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrderBid::new(30));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrderBid::new(25));
        tree.insert(TEST_BLOCK_WIDTH, TestOrderBid::new(20));
        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrderBid::new(15));

        tree.remove_by_value(&TestOrderBid::new(40));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_remove_right_left() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);
        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrderBid::new(20));
        tree.insert(TEST_BLOCK_WIDTH, TestOrderBid::new(30));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrderBid::new(40));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrderBid::new(35));

        tree.remove_by_value(&TestOrderBid::new(20));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_remove_left_right() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);
        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrderBid::new(20));
        tree.insert(TEST_BLOCK_WIDTH, TestOrderBid::new(30));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrderBid::new(40));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrderBid::new(25));

        tree.remove_by_value(&TestOrderBid::new(40));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_remove_red_left_sibling() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);
        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrderBid::new(30));
        tree.insert(TEST_BLOCK_WIDTH, TestOrderBid::new(20));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrderBid::new(15));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrderBid::new(10));
        tree.insert(TEST_BLOCK_WIDTH * 4, TestOrderBid::new(5));

        tree.insert(TEST_BLOCK_WIDTH * 5, TestOrderBid::new(1));
        tree.remove_by_value(&TestOrderBid::new(1));
        tree.remove_by_value(&TestOrderBid::new(30));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_remove_red_right_sibling() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);
        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrderBid::new(10));
        tree.insert(TEST_BLOCK_WIDTH, TestOrderBid::new(20));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrderBid::new(25));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrderBid::new(30));
        tree.insert(TEST_BLOCK_WIDTH * 4, TestOrderBid::new(35));

        tree.insert(TEST_BLOCK_WIDTH * 5, TestOrderBid::new(45));
        tree.remove_by_value(&TestOrderBid::new(45));
        tree.remove_by_value(&TestOrderBid::new(10));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_insert_left_right() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);
        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrderBid::new(100));
        tree.insert(TEST_BLOCK_WIDTH, TestOrderBid::new(200));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrderBid::new(300));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrderBid::new(250));
        tree.insert(TEST_BLOCK_WIDTH * 4, TestOrderBid::new(275));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_insert_left_right_onto_empty() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        tree.insert(TEST_BLOCK_WIDTH * 12, TestOrderBid::new(4500));
        tree.insert(TEST_BLOCK_WIDTH * 13, TestOrderBid::new(5500));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_get_next_lower_index() {
        let mut data: [u8; 100000] = [0; 100000];
        let tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);
        assert_eq!(tree.get_next_lower_index::<TestOrderBid>(NIL), NIL);
        assert_eq!(
            tree.get_next_lower_index::<TestOrderBid>(TEST_BLOCK_WIDTH * 6),
            TEST_BLOCK_WIDTH * 5
        );
        assert_eq!(
            tree.get_next_lower_index::<TestOrderBid>(TEST_BLOCK_WIDTH * 5),
            TEST_BLOCK_WIDTH * 4
        );
        assert_eq!(
            tree.get_next_lower_index::<TestOrderBid>(TEST_BLOCK_WIDTH * 4),
            TEST_BLOCK_WIDTH * 3
        );
        assert_eq!(
            tree.get_next_lower_index::<TestOrderBid>(TEST_BLOCK_WIDTH * 3),
            TEST_BLOCK_WIDTH * 2
        );
        assert_eq!(
            tree.get_next_lower_index::<TestOrderBid>(TEST_BLOCK_WIDTH * 2),
            TEST_BLOCK_WIDTH
        );
        assert_eq!(
            tree.get_next_lower_index::<TestOrderBid>(TEST_BLOCK_WIDTH),
            NIL
        );
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_empty_max() {
        let mut data: [u8; 100000] = [0; 100000];
        let tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);
        assert_eq!(tree.lookup_max_index::<TestOrderBid>(), NIL);
        assert_eq!(tree.get_max_index(), NIL);
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_node_equality() {
        let mut data1: [u8; 100000] = [0; 100000];
        let mut data2: [u8; 100000] = [0; 100000];
        let _tree1: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data1);
        let _tree2: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data2);
        assert_ne!(
            get_helper::<RBNode<TestOrderBid>>(&mut data1, 1 * TEST_BLOCK_WIDTH),
            get_helper::<RBNode<TestOrderBid>>(&mut data2, 2 * TEST_BLOCK_WIDTH)
        );
    }

    #[test]
    fn test_insert_equal() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = init_simple_tree(&mut data);

        tree.insert(TEST_BLOCK_WIDTH * 12, TestOrderBid::new(4000));
        tree.insert(TEST_BLOCK_WIDTH * 13, TestOrderBid::new(5000));
        tree.insert(TEST_BLOCK_WIDTH * 14, TestOrderBid::new(1000));
        tree.insert(TEST_BLOCK_WIDTH * 15, TestOrderBid::new(1000));
        tree.insert(TEST_BLOCK_WIDTH * 16, TestOrderBid::new(1000));
        tree.insert(TEST_BLOCK_WIDTH * 17, TestOrderBid::new(1000));
        tree.insert(TEST_BLOCK_WIDTH * 18, TestOrderBid::new(1000));
        tree.insert(TEST_BLOCK_WIDTH * 19, TestOrderBid::new(1000));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_insert_and_remove_complex() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);

        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrderBid::new(0));
        tree.insert(TEST_BLOCK_WIDTH * 1, TestOrderBid::new(1064));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrderBid::new(4128));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrderBid::new(2192));
        tree.insert(TEST_BLOCK_WIDTH * 4, TestOrderBid::new(5256));
        tree.insert(TEST_BLOCK_WIDTH * 5, TestOrderBid::new(3320));
        tree.insert(TEST_BLOCK_WIDTH * 6, TestOrderBid::new(8384));
        tree.insert(TEST_BLOCK_WIDTH * 7, TestOrderBid::new(7448));
        tree.insert(TEST_BLOCK_WIDTH * 8, TestOrderBid::new(6512));
        tree.remove_by_index(TEST_BLOCK_WIDTH * 6);
        tree.remove_by_index(TEST_BLOCK_WIDTH * 7);
        tree.remove_by_index(TEST_BLOCK_WIDTH * 8);
        tree.remove_by_index(TEST_BLOCK_WIDTH * 4);
        tree.remove_by_index(TEST_BLOCK_WIDTH * 2);

        tree.verify_rb_tree::<TestOrderBid>();

        // Silently fails to remove NIL
        tree.remove_by_index(NIL);
    }

    #[test]
    fn test_mixed_operations_match_fifo_model() {
        const SLOTS: usize = 64;
        #[repr(align(8))]
        struct AlignedData([u8; SLOTS * TEST_BLOCK_WIDTH as usize]);

        for cache_max in [true, false] {
            for seed in 1..=32_u64 {
                let mut data = AlignedData([0; SLOTS * TEST_BLOCK_WIDTH as usize]);
                let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data.0, NIL, NIL);
                let mut model: [Option<(u64, u64)>; SLOTS] = [None; SLOTS];
                let mut random = seed;

                for sequence in 0..1024_u64 {
                    random ^= random << 13;
                    random ^= random >> 7;
                    random ^= random << 17;
                    let slot = random as usize % SLOTS;
                    if !cache_max && tree.root_index != NIL {
                        tree.max_index = NIL;
                    }

                    // Mix arbitrary deletion, best-order deletion, NIL, and
                    // reused slots. The small key space exercises equal-key
                    // FIFO through rotations and successor swaps.
                    let index = if sequence % 7 == 0 {
                        tree.lookup_max_index::<TestOrderBid>()
                    } else if model[slot].is_some() {
                        slot as DataIndex * TEST_BLOCK_WIDTH
                    } else {
                        let value = (random >> 32) % 16;
                        tree.insert(
                            slot as DataIndex * TEST_BLOCK_WIDTH,
                            TestOrderBid::new(value),
                        );
                        model[slot] = Some((value, sequence));
                        NIL
                    };
                    tree.remove_by_index(index);
                    if index != NIL {
                        model[(index / TEST_BLOCK_WIDTH) as usize] = None;
                    }

                    let mut expected: Vec<_> = model
                        .iter()
                        .enumerate()
                        .filter_map(|(slot, entry)| {
                            entry.map(|(value, inserted)| {
                                (
                                    std::cmp::Reverse(value),
                                    inserted,
                                    slot as DataIndex * TEST_BLOCK_WIDTH,
                                )
                            })
                        })
                        .collect();
                    expected.sort();
                    let expected_max = expected.first().map_or(NIL, |entry| entry.2);
                    let actual_max = tree.lookup_max_index::<TestOrderBid>();
                    assert_eq!(actual_max, expected_max);
                    if cache_max || tree.max_index != NIL {
                        assert_eq!(tree.max_index, expected_max);
                    }

                    // Give the test iterator a maximum even when the live
                    // tree deliberately does not maintain its cache.
                    let view = RedBlackTreeReadOnly::<TestOrderBid>::new(
                        tree.data,
                        tree.root_index,
                        actual_max,
                    );
                    view.verify_rb_tree::<TestOrderBid>();
                    if view.root_index != NIL {
                        assert_eq!(
                            view.get_color::<TestOrderBid>(view.root_index),
                            Color::Black
                        );
                        assert_eq!(view.get_parent_index::<TestOrderBid>(view.root_index), NIL);
                    }
                    let actual: Vec<_> = view
                        .node_iter::<TestOrderBid>()
                        .take(SLOTS + 1)
                        .map(|(index, node)| {
                            for child in [node.left, node.right] {
                                if child != NIL {
                                    assert_eq!(view.get_parent_index::<TestOrderBid>(child), index);
                                }
                            }
                            (index, node.value.order_id)
                        })
                        .collect();
                    let expected: Vec<_> = expected
                        .into_iter()
                        .map(|(value, _, index)| (index, value.0))
                        .collect();
                    assert_eq!(actual, expected, "seed {seed}, operation {sequence}");
                }

                // Drain the remaining tree, including its final black root.
                while tree.root_index != NIL {
                    tree.remove_by_index(tree.lookup_max_index::<TestOrderBid>());
                    tree.verify_rb_tree::<TestOrderBid>();
                }
                assert_eq!(tree.max_index, NIL);
            }
        }
    }

    //                   B
    //              /        \
    //             R          R
    //           /    \     /   \
    //          B     B     B   (B)
    //               /
    //             R
    // Remove (B)
    //                   5
    //              /        \
    //             2          7
    //           /    \     /   \
    //          1     4     6   (8)
    //               /
    //             3
    // Remove (8)
    #[test]
    fn test_regression_1() {
        let mut data: [u8; 100000] = [0; 100000];
        *get_mut_helper(&mut data, 1 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 2 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(1),
        };
        *get_mut_helper(&mut data, 2 * TEST_BLOCK_WIDTH) = RBNode {
            left: 1 * TEST_BLOCK_WIDTH,
            right: 4 * TEST_BLOCK_WIDTH,
            parent: 5 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(2),
        };
        *get_mut_helper(&mut data, 3 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 4 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(3),
        };
        *get_mut_helper(&mut data, 4 * TEST_BLOCK_WIDTH) = RBNode {
            left: 3 * TEST_BLOCK_WIDTH,
            right: NIL,
            parent: 2 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(4),
        };
        *get_mut_helper(&mut data, 5 * TEST_BLOCK_WIDTH) = RBNode {
            left: 2 * TEST_BLOCK_WIDTH,
            right: 7 * TEST_BLOCK_WIDTH,
            parent: NIL,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(5),
        };
        *get_mut_helper(&mut data, 6 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 7 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(6),
        };
        *get_mut_helper(&mut data, 7 * TEST_BLOCK_WIDTH) = RBNode {
            left: 6 * TEST_BLOCK_WIDTH,
            right: 8 * TEST_BLOCK_WIDTH,
            parent: 5 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(7),
        };
        *get_mut_helper(&mut data, 8 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 7 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(8),
        };

        let mut tree: RedBlackTree<TestOrderBid> =
            RedBlackTree::new(&mut data, 5 * TEST_BLOCK_WIDTH, NIL);
        tree.verify_rb_tree::<TestOrderBid>();

        tree.remove_by_index(8 * TEST_BLOCK_WIDTH);

        tree.verify_rb_tree::<TestOrderBid>();
    }

    //                  (B)
    //              /        \
    //             R          B
    //           /    \     /
    //          B     B     R
    //               / \
    //             R    R
    // Remove (B)
    //                  (6)
    //              /        \
    //             2          8
    //           /    \     /
    //          1     4     7
    //               / \
    //             3    5
    // Remove (6)
    #[test]
    fn test_regression_2() {
        let mut data: [u8; 100000] = [0; 100000];
        *get_mut_helper(&mut data, 1 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 2 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(1),
        };
        *get_mut_helper(&mut data, 2 * TEST_BLOCK_WIDTH) = RBNode {
            left: 1 * TEST_BLOCK_WIDTH,
            right: 4 * TEST_BLOCK_WIDTH,
            parent: 6 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(2),
        };
        *get_mut_helper(&mut data, 3 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 4 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(3),
        };
        *get_mut_helper(&mut data, 4 * TEST_BLOCK_WIDTH) = RBNode {
            left: 3 * TEST_BLOCK_WIDTH,
            right: 5 * TEST_BLOCK_WIDTH,
            parent: 2 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(4),
        };
        *get_mut_helper(&mut data, 5 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 4 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(5),
        };
        *get_mut_helper(&mut data, 6 * TEST_BLOCK_WIDTH) = RBNode {
            left: 2 * TEST_BLOCK_WIDTH,
            right: 8 * TEST_BLOCK_WIDTH,
            parent: NIL,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(6),
        };
        *get_mut_helper(&mut data, 7 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 8 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(7),
        };
        *get_mut_helper(&mut data, 8 * TEST_BLOCK_WIDTH) = RBNode {
            left: 7 * TEST_BLOCK_WIDTH,
            right: NIL,
            parent: 6 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(8),
        };

        let mut tree: RedBlackTree<TestOrderBid> =
            RedBlackTree::new(&mut data, 6 * TEST_BLOCK_WIDTH, NIL);
        tree.verify_rb_tree::<TestOrderBid>();

        tree.remove_by_index(6 * TEST_BLOCK_WIDTH);

        tree.verify_rb_tree::<TestOrderBid>();
    }

    //                   B
    //              /        \
    //             B          B
    //           /    \     /   \
    //          B     B     R   (B)
    //               /     / \
    //             R      B   B
    //                         \
    //                          R
    // Remove (B)
    //                   5
    //              /        \
    //             2          10
    //           /    \     /   \
    //          1     4     7   (11)
    //               /     / \
    //             3      6   8
    //                         \
    //                          9
    // Remove (11)
    #[test]
    fn test_regression_3() {
        let mut data: [u8; 100000] = [0; 100000];
        *get_mut_helper(&mut data, 1 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 2 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(1),
        };
        *get_mut_helper(&mut data, 2 * TEST_BLOCK_WIDTH) = RBNode {
            left: 1 * TEST_BLOCK_WIDTH,
            right: 4 * TEST_BLOCK_WIDTH,
            parent: 5 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(2),
        };
        *get_mut_helper(&mut data, 3 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 4 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(3),
        };
        *get_mut_helper(&mut data, 4 * TEST_BLOCK_WIDTH) = RBNode {
            left: 3 * TEST_BLOCK_WIDTH,
            right: NIL,
            parent: 2 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(4),
        };
        *get_mut_helper(&mut data, 5 * TEST_BLOCK_WIDTH) = RBNode {
            left: 2 * TEST_BLOCK_WIDTH,
            right: 10 * TEST_BLOCK_WIDTH,
            parent: NIL,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(5),
        };
        *get_mut_helper(&mut data, 6 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 7 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(6),
        };
        *get_mut_helper(&mut data, 7 * TEST_BLOCK_WIDTH) = RBNode {
            left: 6 * TEST_BLOCK_WIDTH,
            right: 8 * TEST_BLOCK_WIDTH,
            parent: 10 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(7),
        };
        *get_mut_helper(&mut data, 8 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: 9 * TEST_BLOCK_WIDTH,
            parent: 7 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(8),
        };
        *get_mut_helper(&mut data, 9 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 8 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(9),
        };
        *get_mut_helper(&mut data, 10 * TEST_BLOCK_WIDTH) = RBNode {
            left: 7 * TEST_BLOCK_WIDTH,
            right: 11 * TEST_BLOCK_WIDTH,
            parent: 5 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(10),
        };
        *get_mut_helper(&mut data, 11 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 10 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(11),
        };
        let mut tree: RedBlackTree<TestOrderBid> =
            RedBlackTree::new(&mut data, 5 * TEST_BLOCK_WIDTH, NIL);
        tree.verify_rb_tree::<TestOrderBid>();

        tree.remove_by_index(11 * TEST_BLOCK_WIDTH);

        tree.verify_rb_tree::<TestOrderBid>();
    }

    // This case would try to rotate beyond the root of the tree in the second
    // iteration of the rebalance step.
    //
    // indent spaces = depth*2
    // R/B = node color
    // 0-5 = index in backing array / TEST_BLOCK_WIDTH
    // 0-1 = node value
    //
    //     R:4:1
    //     * B:5:0
    //   B:2:0
    //     R:3:0
    // R:0:0
    //   B:1:0
    // Add (*)
    #[test]
    fn test_regression_4() {
        let mut data: [u8; 100000] = [0; 100000];
        *get_mut_helper(&mut data, 0 * TEST_BLOCK_WIDTH) = RBNode {
            left: 2 * TEST_BLOCK_WIDTH,
            right: 1 * TEST_BLOCK_WIDTH,
            parent: NIL,
            color: Color::Red,
            value: TestOrderAsk::new(0),
            payload_type: 0,
            _unused_padding: 0,
        };
        *get_mut_helper(&mut data, 1 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 0 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            value: TestOrderAsk::new(0),
            payload_type: 0,
            _unused_padding: 0,
        };
        *get_mut_helper(&mut data, 2 * TEST_BLOCK_WIDTH) = RBNode {
            left: 4 * TEST_BLOCK_WIDTH,
            right: 3 * TEST_BLOCK_WIDTH,
            parent: 0 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            value: TestOrderAsk::new(0),
            payload_type: 0,
            _unused_padding: 0,
        };
        *get_mut_helper(&mut data, 3 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 2 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            value: TestOrderAsk::new(0),
            payload_type: 0,
            _unused_padding: 0,
        };
        *get_mut_helper(&mut data, 4 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 2 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            value: TestOrderAsk::new(1),
            payload_type: 0,
            _unused_padding: 0,
        };
        let mut tree: RedBlackTree<TestOrderAsk> =
            RedBlackTree::new(&mut data, 0 * TEST_BLOCK_WIDTH, 1 * TEST_BLOCK_WIDTH);
        tree.verify_rb_tree::<TestOrderBid>();
        tree.pretty_print::<TestOrderBid>();

        tree.insert(5 * TEST_BLOCK_WIDTH, TestOrderAsk::new(0));
        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_regression_5() {
        let mut data: [u8; 100000] = [0; 100000];
        *get_mut_helper(&mut data, 1 * TEST_BLOCK_WIDTH) = RBNode {
            left: 2 * TEST_BLOCK_WIDTH,
            right: 3 * TEST_BLOCK_WIDTH,
            parent: NIL,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(1),
        };
        *get_mut_helper(&mut data, 2 * TEST_BLOCK_WIDTH) = RBNode {
            left: 4 * TEST_BLOCK_WIDTH,
            right: 22 * TEST_BLOCK_WIDTH,
            parent: 1 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(2),
        };
        *get_mut_helper(&mut data, 3 * TEST_BLOCK_WIDTH) = RBNode {
            left: 29 * TEST_BLOCK_WIDTH,
            right: 5 * TEST_BLOCK_WIDTH,
            parent: 1 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(3),
        };
        *get_mut_helper(&mut data, 4 * TEST_BLOCK_WIDTH) = RBNode {
            left: 6 * TEST_BLOCK_WIDTH,
            right: 7 * TEST_BLOCK_WIDTH,
            parent: 2 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(4),
        };
        *get_mut_helper(&mut data, 5 * TEST_BLOCK_WIDTH) = RBNode {
            left: 8 * TEST_BLOCK_WIDTH,
            right: 9 * TEST_BLOCK_WIDTH,
            parent: 3 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(5),
        };
        *get_mut_helper(&mut data, 6 * TEST_BLOCK_WIDTH) = RBNode {
            left: 10 * TEST_BLOCK_WIDTH,
            right: 20 * TEST_BLOCK_WIDTH,
            parent: 4 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(6),
        };
        *get_mut_helper(&mut data, 7 * TEST_BLOCK_WIDTH) = RBNode {
            left: 11 * TEST_BLOCK_WIDTH,
            right: 12 * TEST_BLOCK_WIDTH,
            parent: 4 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(7),
        };
        *get_mut_helper(&mut data, 8 * TEST_BLOCK_WIDTH) = RBNode {
            left: 13 * TEST_BLOCK_WIDTH,
            right: 21 * TEST_BLOCK_WIDTH,
            parent: 5 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(8),
        };
        *get_mut_helper(&mut data, 9 * TEST_BLOCK_WIDTH) = RBNode {
            left: 14 * TEST_BLOCK_WIDTH,
            right: 15 * TEST_BLOCK_WIDTH,
            parent: 5 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(9),
        };
        *get_mut_helper(&mut data, 10 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 6 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(10),
        };
        *get_mut_helper(&mut data, 11 * TEST_BLOCK_WIDTH) = RBNode {
            left: 16 * TEST_BLOCK_WIDTH,
            right: 17 * TEST_BLOCK_WIDTH,
            parent: 7 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(11),
        };
        *get_mut_helper(&mut data, 12 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 7 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(12),
        };
        *get_mut_helper(&mut data, 13 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 8 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(13),
        };
        *get_mut_helper(&mut data, 14 * TEST_BLOCK_WIDTH) = RBNode {
            left: 18 * TEST_BLOCK_WIDTH,
            right: 19 * TEST_BLOCK_WIDTH,
            parent: 9 * TEST_BLOCK_WIDTH,
            color: Color::Red,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(14),
        };
        *get_mut_helper(&mut data, 15 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 9 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(15),
        };
        *get_mut_helper(&mut data, 16 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 11 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(16),
        };
        *get_mut_helper(&mut data, 17 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 11 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(17),
        };
        *get_mut_helper(&mut data, 18 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 14 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(18),
        };
        *get_mut_helper(&mut data, 19 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 14 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(19),
        };
        *get_mut_helper(&mut data, 20 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 6 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(20),
        };
        *get_mut_helper(&mut data, 21 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 8 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(21),
        };
        *get_mut_helper(&mut data, 22 * TEST_BLOCK_WIDTH) = RBNode {
            left: 23 * TEST_BLOCK_WIDTH,
            right: 24 * TEST_BLOCK_WIDTH,
            parent: 2 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(22),
        };
        *get_mut_helper(&mut data, 23 * TEST_BLOCK_WIDTH) = RBNode {
            left: 25 * TEST_BLOCK_WIDTH,
            right: 26 * TEST_BLOCK_WIDTH,
            parent: 22 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(23),
        };
        *get_mut_helper(&mut data, 24 * TEST_BLOCK_WIDTH) = RBNode {
            left: 27 * TEST_BLOCK_WIDTH,
            right: 28 * TEST_BLOCK_WIDTH,
            parent: 22 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(24),
        };
        *get_mut_helper(&mut data, 25 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 23 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(25),
        };
        *get_mut_helper(&mut data, 26 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 23 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(26),
        };
        *get_mut_helper(&mut data, 27 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 24 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(27),
        };
        *get_mut_helper(&mut data, 28 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 24 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(28),
        };
        *get_mut_helper(&mut data, 29 * TEST_BLOCK_WIDTH) = RBNode {
            left: 30 * TEST_BLOCK_WIDTH,
            right: 31 * TEST_BLOCK_WIDTH,
            parent: 3 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(29),
        };
        *get_mut_helper(&mut data, 30 * TEST_BLOCK_WIDTH) = RBNode {
            left: 32 * TEST_BLOCK_WIDTH,
            right: 33 * TEST_BLOCK_WIDTH,
            parent: 29 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(30),
        };
        *get_mut_helper(&mut data, 31 * TEST_BLOCK_WIDTH) = RBNode {
            left: 34 * TEST_BLOCK_WIDTH,
            right: 35 * TEST_BLOCK_WIDTH,
            parent: 29 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(31),
        };
        *get_mut_helper(&mut data, 32 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 30 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(32),
        };
        *get_mut_helper(&mut data, 33 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 30 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(33),
        };
        *get_mut_helper(&mut data, 34 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 31 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(34),
        };
        *get_mut_helper(&mut data, 35 * TEST_BLOCK_WIDTH) = RBNode {
            left: NIL,
            right: NIL,
            parent: 31 * TEST_BLOCK_WIDTH,
            color: Color::Black,
            payload_type: 0,
            _unused_padding: 0,
            value: TestOrderBid::new(35),
        };

        let mut tree: RedBlackTree<TestOrderBid> =
            RedBlackTree::new(&mut data, 1 * TEST_BLOCK_WIDTH, 15 * TEST_BLOCK_WIDTH);
        tree.verify_rb_tree::<TestOrderBid>();

        tree.remove_by_index(6 * TEST_BLOCK_WIDTH);

        tree.verify_rb_tree::<TestOrderBid>();
    }

    #[test]
    fn test_read_only() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrderBid> = RedBlackTree::new(&mut data, NIL, NIL);

        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrderBid::new(1111));
        tree.insert(TEST_BLOCK_WIDTH, TestOrderBid::new(1234));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrderBid::new(1000));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrderBid::new(2000));
        tree.insert(TEST_BLOCK_WIDTH * 4, TestOrderBid::new(3000));
        tree.insert(TEST_BLOCK_WIDTH * 5, TestOrderBid::new(4000));
        tree.insert(TEST_BLOCK_WIDTH * 6, TestOrderBid::new(5000));
        tree.insert(TEST_BLOCK_WIDTH * 7, TestOrderBid::new(6000));
        let root_index: DataIndex = tree.get_root_index();
        drop(tree);

        let tree: RedBlackTreeReadOnly<TestOrderBid> =
            RedBlackTreeReadOnly::new(&data, root_index, NIL);
        for _ in tree.iter::<TestOrderBid>() {
            println!("Iteration in read only tree");
        }
        tree.data();
        assert_eq!(tree.root_index(), root_index);
        assert_eq!(tree.max_index(), NIL);
    }

    #[derive(Copy, Clone, Pod, Zeroable)]
    #[repr(C)]
    struct TestOrder2 {
        order_id: u64,
        nonce: u64,
        padding: [u64; 15],
    }

    impl Ord for TestOrder2 {
        fn cmp(&self, other: &Self) -> Ordering {
            (self.order_id).cmp(&(other.order_id))
        }
    }

    impl PartialOrd for TestOrder2 {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }

    impl PartialEq for TestOrder2 {
        fn eq(&self, other: &Self) -> bool {
            (self.order_id) == (other.order_id) && (self.nonce) == (other.nonce)
        }
    }

    impl Eq for TestOrder2 {}

    impl Display for TestOrder2 {
        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            write!(f, "{}", self.order_id)
        }
    }

    impl TestOrder2 {
        fn new(order_id: u64, nonce: u64) -> Self {
            TestOrder2 {
                order_id,
                nonce,
                padding: [0; 15],
            }
        }
    }

    // Equal lookup keys but not equal nodes.
    #[test]
    fn lookup_by_identity_prunes_other_keys_and_finds_rotated_duplicates() {
        use std::cell::Cell;

        let stride = size_of::<RBNode<TestOrder2>>() as DataIndex;
        let mut data = vec![0; stride as usize * 1024];
        let mut tree = RedBlackTree::<TestOrder2>::new(&mut data, NIL, NIL);
        for slot in 0..1024 {
            // Identity order deliberately differs from insertion order.
            tree.insert(
                slot * stride,
                TestOrder2::new((slot / 4).into(), (1023 - slot).into()),
            );
        }
        let tree = RedBlackTreeReadOnly::<TestOrder2>::new(tree.data, tree.root_index, NIL);
        for slot in 0..1024 {
            let visits = Cell::new(0);
            let compare = |order: &TestOrder2| {
                visits.set(visits.get() + 1);
                order.order_id.cmp(&u64::from(slot / 4))
            };
            assert_eq!(
                tree.lookup_index_by(&compare, &|order| order.nonce == u64::from(1023 - slot)),
                slot * stride
            );
            assert!(visits.get() < 64, "lookup must not scan the whole tree");
            visits.set(0);
            assert_eq!(
                tree.lookup_index_by(&compare, &|order| order.nonce == 1024),
                NIL
            );
            assert!(visits.get() < 64);
        }
        assert_eq!(tree.lookup_index_by(&|_| Ordering::Less, &|_| true), NIL);
    }

    // Equal lookup keys but not equal nodes.
    #[test]
    fn test_lookup_equal() {
        let mut data: [u8; 100000] = [0; 100000];
        let mut tree: RedBlackTree<TestOrder2> = RedBlackTree::new(&mut data, NIL, NIL);

        tree.insert(TEST_BLOCK_WIDTH * 0, TestOrder2::new(1000, 1234));
        tree.insert(TEST_BLOCK_WIDTH * 1, TestOrder2::new(1000, 2345));
        tree.insert(TEST_BLOCK_WIDTH * 2, TestOrder2::new(1000, 3456));
        tree.insert(TEST_BLOCK_WIDTH * 3, TestOrder2::new(1000, 4567));
        tree.insert(TEST_BLOCK_WIDTH * 4, TestOrder2::new(1000, 5678));
        tree.insert(TEST_BLOCK_WIDTH * 5, TestOrder2::new(1000, 6789));
        tree.insert(TEST_BLOCK_WIDTH * 6, TestOrder2::new(1000, 7890));
        tree.lookup_index(&TestOrder2::new(1_000, 1234));
        tree.lookup_index(&TestOrder2::new(1_000, 4567));
        tree.lookup_index(&TestOrder2::new(1_000, 7890));
    }
}

#[cfg(test)]
mod tagged_insert_tests {
    use super::{test::TestOrderBid, *};

    #[test]
    fn tagged_insert_matches_insert_then_tag() {
        let values = [5, 3, 8, 1, 4, 7, 9, 3, 5, 8, 0, 12, 11, 10, 6];
        let stride = std::mem::size_of::<RBNode<TestOrderBid>>();
        let mut actual_data = vec![0u8; stride * values.len()];
        let mut reference_data = actual_data.clone();
        let mut actual = RedBlackTree::new(&mut actual_data, NIL, NIL);
        let mut reference = RedBlackTree::new(&mut reference_data, NIL, NIL);
        for (i, value) in values.into_iter().enumerate() {
            let index = (i * stride) as DataIndex;
            let tag = match i % 3 {
                0 => {
                    actual.insert_with_payload_type::<2>(index, TestOrderBid::new(value));
                    2
                }
                1 => {
                    actual.insert_with_payload_type::<255>(index, TestOrderBid::new(value));
                    255
                }
                _ => {
                    actual.insert(index, TestOrderBid::new(value));
                    0
                }
            };
            reference.insert(index, TestOrderBid::new(value));
            get_mut_helper::<RBNode<TestOrderBid>>(reference.data, index).set_payload_type(tag);
            assert_eq!(actual.get_root_index(), reference.get_root_index());
            assert_eq!(actual.get_max_index(), reference.get_max_index());
            assert_eq!(actual.data, reference.data);
        }
        for i in [3, 0, 8, 4, 13, 1] {
            let index = (i * stride) as DataIndex;
            actual.remove_by_index(index);
            reference.remove_by_index(index);
            assert_eq!(actual.get_root_index(), reference.get_root_index());
            assert_eq!(actual.get_max_index(), reference.get_max_index());
            assert_eq!(actual.data, reference.data);
            actual.insert_with_payload_type::<2>(index, TestOrderBid::new(i as u64 + 20));
            reference.insert(index, TestOrderBid::new(i as u64 + 20));
            get_mut_helper::<RBNode<TestOrderBid>>(reference.data, index).set_payload_type(2);
            assert_eq!(actual.get_root_index(), reference.get_root_index());
            assert_eq!(actual.get_max_index(), reference.get_max_index());
            assert_eq!(actual.data, reference.data);
        }
    }

    #[test]
    fn insert_at_max_and_in_place_match_standard_insert() {
        let stride = std::mem::size_of::<RBNode<TestOrderBid>>();
        let n = 64usize;
        let mut in_place_data = vec![0u8; stride * n];
        let mut ref_data = vec![0u8; stride * n];
        let mut in_place = RedBlackTree::<TestOrderBid>::new(&mut in_place_data, NIL, NIL);
        let mut reference = RedBlackTree::<TestOrderBid>::new(&mut ref_data, NIL, NIL);

        for i in 0..n {
            let index = (i * stride) as DataIndex;
            let value = TestOrderBid::new((i as u64 + 1) * 10);
            {
                let node = get_mut_helper::<RBNode<TestOrderBid>>(in_place.data, index);
                node.set_payload_type(2);
                *node.get_mut_value() = value;
            }
            in_place.insert_at_max_in_place(index);
            reference.insert_with_payload_type::<2>(index, value);

            assert_eq!(in_place.get_root_index(), reference.get_root_index());
            assert_eq!(in_place.get_max_index(), reference.get_max_index());
            assert_eq!(in_place.data, reference.data);
        }

        // Sweep removing the maximum all the way down to empty.
        while in_place.get_max_index() != NIL {
            let max_idx = in_place.get_max_index();
            in_place.remove_by_index(max_idx);
            reference.remove_by_index(max_idx);
            assert_eq!(in_place.get_root_index(), reference.get_root_index());
            assert_eq!(in_place.get_max_index(), reference.get_max_index());
            in_place.verify_rb_tree::<TestOrderBid>();
        }
        assert_eq!(in_place.get_root_index(), NIL);
        assert_eq!(reference.get_root_index(), NIL);
    }

    #[test]
    fn lookup_index_with_max_hint_handles_past_max_match_and_mid_tree() {
        let stride = std::mem::size_of::<RBNode<TestOrderBid>>();
        let values = [10u64, 20, 30, 40, 50, 60, 70];
        let mut data = vec![0u8; stride * values.len()];
        let mut tree = RedBlackTree::<TestOrderBid>::new(&mut data, NIL, NIL);
        for (i, &v) in values.iter().enumerate() {
            tree.insert((i * stride) as DataIndex, TestOrderBid::new(v));
        }
        let ro = RedBlackTreeReadOnly::<TestOrderBid>::new(
            tree.data,
            tree.get_root_index(),
            tree.get_max_index(),
        );
        let lookup = |target: u64| {
            ro.lookup_index_with_max_hint(
                &|node: &TestOrderBid| match node.order_id().cmp(&target) {
                    Ordering::Equal => LookupStep::Match,
                    Ordering::Greater => {
                        if node.order_id() == target + 1 {
                            LookupStep::Match
                        } else {
                            LookupStep::Left
                        }
                    }
                    Ordering::Less => {
                        if target == node.order_id() + 1 {
                            LookupStep::Match
                        } else {
                            LookupStep::Right
                        }
                    }
                },
                &|max_node: &TestOrderBid| target > max_node.order_id() + 1,
                &|max_node: &TestOrderBid| target > max_node.order_id(),
            )
        };

        // Strictly past max (+2): O(1) miss and append-at-max hint.
        assert_eq!(lookup(72), (NIL, true));
        // Off-by-one above max: coalesces into max.
        assert_eq!(lookup(71), (tree.get_max_index(), false));
        // Exact match at max: coalesces into max.
        assert_eq!(lookup(70), (tree.get_max_index(), false));
        // Mid-tree exact & off-by-one hits.
        assert_eq!(lookup(30), ((2 * stride) as DataIndex, false));
        assert_eq!(lookup(31), ((2 * stride) as DataIndex, false));
        // Mid-tree miss.
        assert_eq!(lookup(35), (NIL, false));
    }
}
