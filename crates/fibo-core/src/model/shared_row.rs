//! One row of a table the host copies whole on every commit (#537): the copy shares each
//! row, and only a row written through `DerefMut` is copied. Rows a commit did not write
//! stay the same allocation, so comparing before and after skips them by address.
//! Serialized as the row itself: the wire and stored formats do not change.
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::Arc;

#[derive(Default)]
pub struct SharedRow<T>(Arc<T>);

impl<T> SharedRow<T> {
    pub fn new(row: T) -> Self {
        Self(Arc::new(row))
    }
    /// The same allocation: a copy of the table that never wrote this row.
    pub fn same(a: &Self, b: &Self) -> bool {
        Arc::ptr_eq(&a.0, &b.0)
    }
}
impl<T: Clone> SharedRow<T> {
    pub fn into_inner(self) -> T {
        Arc::unwrap_or_clone(self.0)
    }
}
impl<T> Clone for SharedRow<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}
impl<T> std::ops::Deref for SharedRow<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}
/// Writing copies the row first when another table copy still shares it.
impl<T: Clone> std::ops::DerefMut for SharedRow<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}
impl<T> AsRef<T> for SharedRow<T> {
    fn as_ref(&self) -> &T {
        &self.0
    }
}
impl<T> std::borrow::Borrow<T> for SharedRow<T> {
    fn borrow(&self) -> &T {
        &self.0
    }
}
impl<T> From<T> for SharedRow<T> {
    fn from(row: T) -> Self {
        Self::new(row)
    }
}
impl<T: PartialEq> PartialEq for SharedRow<T> {
    fn eq(&self, other: &Self) -> bool {
        Self::same(self, other) || *self.0 == *other.0
    }
}
impl<T: Eq> Eq for SharedRow<T> {}
impl<T: PartialEq> PartialEq<T> for SharedRow<T> {
    fn eq(&self, other: &T) -> bool {
        *self.0 == *other
    }
}
impl<T: std::fmt::Debug> std::fmt::Debug for SharedRow<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl<T: Serialize> Serialize for SharedRow<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for SharedRow<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        T::deserialize(d).map(Self::new)
    }
}

#[cfg(test)]
mod tests {
    use super::SharedRow;

    #[test]
    fn a_copy_shares_rows_until_one_is_written() {
        let before = vec![
            SharedRow::new(String::from("a")),
            SharedRow::new("b".into()),
        ];
        let mut after = before.clone();
        assert!(SharedRow::same(&before[0], &after[0]));
        after[1].push('!');
        assert!(
            SharedRow::same(&before[0], &after[0]),
            "untouched row copied"
        );
        assert!(!SharedRow::same(&before[1], &after[1]));
        assert_eq!(*before[1], "b", "writing the copy changed the original");
        assert_eq!(*after[1], "b!");
    }

    #[test]
    fn serialized_as_the_row_itself() {
        let row = SharedRow::new(vec![1, 2]);
        assert_eq!(serde_json::to_string(&row).unwrap(), "[1,2]");
        let back: SharedRow<Vec<i32>> = serde_json::from_str("[1,2]").unwrap();
        assert_eq!(back, row);
    }
}
