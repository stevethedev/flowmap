//! Lists the analysis only adds to, and refers to by position.

/// A list that is only ever added to, so every index taken from its length still names an item.
///
/// The walk's data, closures and resolved names, and the workspace's files, are kept
/// this way: lookups by those indexes cannot miss, and [`Arena::at`] says so once.
///
/// Indexes into anything else (the analyzed code, a request's arguments) are not arena
/// indexes: those use `get` and treat a miss as an error or a gap.
#[derive(Debug, Clone)]
pub struct Arena<T>(Vec<T>);

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Arena<T> {
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Adds an item; its index is the length before the call.
    pub fn push(&mut self, item: T) {
        self.0.push(item);
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, T> {
        self.0.iter()
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, T> {
        self.0.iter_mut()
    }

    /// The item at an index this arena gave out.
    #[expect(clippy::indexing_slicing, reason = "an arena only grows, and its indexes come from its own length")]
    #[must_use]
    pub fn at(&self, i: usize) -> &T {
        &self.0[i]
    }

    /// The item at an index this arena gave out, to change.
    #[expect(clippy::indexing_slicing, reason = "an arena only grows, and its indexes come from its own length")]
    pub fn at_mut(&mut self, i: usize) -> &mut T {
        &mut self.0[i]
    }
}

impl<'a, T> IntoIterator for &'a Arena<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a, T> IntoIterator for &'a mut Arena<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter_mut()
    }
}

impl<T> IntoIterator for Arena<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<T> FromIterator<T> for Arena<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::Arena;

    #[test]
    fn an_index_is_the_length_before_the_push() {
        let mut a = Arena::new();
        let first = a.len();
        a.push("x");
        let second = a.len();
        a.push("y");
        *a.at_mut(first) = "z";
        assert_eq!((*a.at(first), *a.at(second), a.len()), ("z", "y", 2));
        assert_eq!(a.iter().copied().collect::<Vec<_>>(), ["z", "y"]);
    }
}
