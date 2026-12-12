//! The session id is shared as well as the card. A host commit, the snapshot,
//! and the recent delta indexes can all refer to one key allocation (#537).
use super::{AgentSession, SharedRow};
use crate::content::Content;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::{Entry, Iter};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

type Id = SharedRow<String>;
type Card = Arc<Content>;

impl Hash for Id {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state)
    }
}

impl std::borrow::Borrow<str> for Id {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ContentMap(FxHashMap<Id, Card>);

impl std::ops::Deref for ContentMap {
    type Target = FxHashMap<Id, Card>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ContentMap {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl ContentMap {
    pub fn insert(&mut self, id: String, card: Card) -> Option<Card> {
        self.0.insert(id.into(), card)
    }
    pub fn entry(&mut self, id: String) -> Entry<'_, Id, Card> {
        self.0.entry(id.into())
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&String, &mut Card) -> bool) {
        self.0.retain(|id, card| keep(id, card))
    }
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.keys().map(|id| id.as_ref())
    }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Card)> {
        self.into_iter()
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&String, &mut Card)> {
        self.0.iter_mut().map(|(id, card)| (id.as_ref(), card))
    }
    pub fn for_sessions(&self, sessions: &[SharedRow<AgentSession>]) -> Self {
        Self(
            sessions
                .iter()
                .filter_map(|session| self.0.get_key_value(&session.id))
                .map(|(id, card)| (id.clone(), Arc::clone(card)))
                .collect(),
        )
    }
    pub(crate) fn shared(&self) -> Iter<'_, Id, Card> {
        self.0.iter()
    }
    /// Only the delta on the wire needs ordinary owned strings.
    pub(crate) fn into_delta(self, keep: impl Fn(&str) -> bool) -> FxHashMap<String, Card> {
        self.0
            .into_iter()
            .filter(|(id, _)| keep(id))
            .map(|(id, card)| (id.into_inner(), card))
            .collect()
    }
}

impl FromIterator<(String, Card)> for ContentMap {
    fn from_iter<I: IntoIterator<Item = (String, Card)>>(iter: I) -> Self {
        Self(iter.into_iter().map(|(id, c)| (id.into(), c)).collect())
    }
}

impl Extend<(String, Card)> for ContentMap {
    fn extend<I: IntoIterator<Item = (String, Card)>>(&mut self, iter: I) {
        self.0
            .extend(iter.into_iter().map(|(id, c)| (Id::new(id), c)));
    }
}

impl<'a> IntoIterator for &'a ContentMap {
    type Item = (&'a String, &'a Card);
    type IntoIter = std::iter::Map<Iter<'a, Id, Card>, fn((&'a Id, &'a Card)) -> Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(|(id, card)| (id.as_ref(), card))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workspace_copy_shares_ids_and_replaces_only_the_changed_card() {
        let card = |title: &str| {
            Arc::new(Content {
                title: title.into(),
                ..Content::default()
            })
        };
        let source = [
            ("s".to_owned(), card("before")),
            ("old".to_owned(), card("hidden")),
        ];
        let old_wire = serde_json::to_value(FxHashMap::from_iter(source)).unwrap();
        let before: ContentMap = serde_json::from_value(old_wire.clone()).unwrap();
        let mut after = before.clone();
        after.insert("s".into(), card("after"));
        let identities = ["s", "old"].map(|s| {
            let (old_key, old_card) = before.get_key_value(s).unwrap();
            let (key, next_card) = after.get_key_value(s).unwrap();
            (Id::same(old_key, key), Arc::ptr_eq(old_card, next_card))
        });
        assert_eq!(identities, [(true, false), (true, true)]);
        assert_eq!(serde_json::to_value(&before).unwrap(), old_wire);
        let expected = FxHashMap::from_iter([
            ("s".to_owned(), card("after")),
            ("old".to_owned(), card("hidden")),
        ]);
        assert_eq!(
            serde_json::to_value(&after).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
    }
}
