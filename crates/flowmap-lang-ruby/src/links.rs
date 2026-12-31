//! Which data hold one Ruby object, and which are elements of another, so a change in place through one name
//! reaches every store that holds the object (Rule 5.2). Nothing here runs or reads code: the walk says what was
//! assigned and what a mutator put where, and asks what a change reaches.

use std::collections::{BTreeMap, BTreeSet};

use flowmap_model::model::D;

/// Each datum's links, each with the `initialize` box whose write set a new object up that way (Rule 3.8), if
/// one did.
type Links = BTreeMap<D, BTreeMap<D, Option<String>>>;

/// The objects data hold. `same` links data that hold one object, both ways: a field and what it was assigned
/// (`@items = l`, `@shown = @items`). `inside` links an element a mutator put into a collection (`@items << item`)
/// to what holds it, one way: a change to the element changes what holds it, not the other way round. `holding`
/// is `inside` the other way. The three change only together, here.
#[derive(Default)]
pub(crate) struct Objects {
    same: Links,
    inside: Links,
    holding: Links,
}

impl Objects {
    /// `d` now holds the object each of `values` holds, as `init_in`'s write set it up.
    pub(crate) fn assign(&mut self, d: D, values: &BTreeSet<D>, init_in: Option<&str>) {
        for &w in values.iter().filter(|&&w| w != d) {
            link(&mut self.same, w, d, init_in.map(str::to_owned));
            link(&mut self.same, d, w, init_in.map(str::to_owned));
        }
    }

    /// `elements` were put into `d` by a change in place, as `init_in`'s write set it up.
    pub(crate) fn contain(&mut self, elements: &BTreeSet<D>, d: D, init_in: Option<&str>) {
        for &e in elements.iter().filter(|&&e| e != d) {
            self.put_inside(e, d, init_in.map(str::to_owned));
        }
    }

    /// `d` is given a new object. What held the old one with it still does: those stay linked to one another,
    /// and to what the old object holds and what holds it. Nothing is inside the new object yet, nor is it inside
    /// anything.
    pub(crate) fn leave(&mut self, d: D) {
        let others: Vec<(D, Option<String>)> = self.same.remove(&d).unwrap_or_default().into_iter().collect();
        let held: Vec<(D, Option<String>)> = self.holding.remove(&d).unwrap_or_default().into_iter().collect();
        let holders: Vec<(D, Option<String>)> = self.inside.remove(&d).unwrap_or_default().into_iter().collect();
        for (e, _) in &held {
            if let Some(links) = self.inside.get_mut(e) {
                links.remove(&d);
            }
        }
        for (c, _) in &holders {
            if let Some(links) = self.holding.get_mut(c) {
                links.remove(&d);
            }
        }
        for (a, init_a) in &others {
            if let Some(links) = self.same.get_mut(a) {
                links.remove(&d);
            }
            for (b, init_b) in &others {
                if a != b {
                    link(&mut self.same, *a, *b, both(init_a.as_ref(), init_b.as_ref()));
                }
            }
            for (e, init_e) in &held {
                self.put_inside(*e, *a, both(init_a.as_ref(), init_e.as_ref()));
            }
            for (c, init_c) in &holders {
                self.put_inside(*a, *c, both(init_a.as_ref(), init_c.as_ref()));
            }
        }
    }

    /// `d` no longer holds the object `partners` hold, as `init_in`'s write set it up: they still hold it together.
    /// Its other links stay.
    pub(crate) fn unlink(&mut self, d: D, partners: &BTreeSet<D>, init_in: Option<&str>) {
        for &p in partners {
            for (from, to) in [(d, p), (p, d)] {
                if let Some(links) = self.same.get_mut(&from) {
                    links.remove(&to);
                }
            }
        }
        for &a in partners {
            for &b in partners.iter().filter(|&&b| b != a) {
                link(&mut self.same, a, b, init_in.map(str::to_owned));
            }
        }
    }

    /// `elements` are no longer inside `d`, given a new object, but inside the old one, which `partners` still hold,
    /// as `init_in`'s write set it up.
    pub(crate) fn hand_over(&mut self, d: D, elements: &BTreeSet<D>, partners: &BTreeSet<D>, init_in: Option<&str>) {
        for &e in elements {
            if let Some(links) = self.inside.get_mut(&e) {
                links.remove(&d);
            }
            if let Some(links) = self.holding.get_mut(&d) {
                links.remove(&e);
            }
            for &p in partners.iter().filter(|&&p| p != e) {
                self.put_inside(e, p, init_in.map(str::to_owned));
            }
        }
    }

    /// What a change in place to `chain` (a datum, then the wholes it is part of) reaches, `chain` left out: what
    /// holds the same object as one of them, or holds what one of them is inside, and so on. Each is `true` when
    /// every link that reaches it was set up by `box_id` (the `initialize` running, or none).
    pub(crate) fn reached(&self, chain: &[D], box_id: Option<&str>) -> BTreeMap<D, bool> {
        let mut reached: BTreeMap<D, bool> = BTreeMap::new();
        let mut todo: Vec<D> = chain.to_vec();
        let mut seen: BTreeSet<D> = chain.iter().copied().collect();
        while let Some(c) = todo.pop() {
            for (&next, init_in) in self.same.get(&c).into_iter().chain(self.inside.get(&c)).flatten() {
                let init = box_id.is_some() && init_in.as_deref() == box_id;
                reached.entry(next).and_modify(|all| *all &= init).or_insert(init);
                if seen.insert(next) {
                    todo.push(next);
                }
            }
        }
        reached.retain(|d, _| !chain.contains(d));
        reached
    }

    /// The element `e` is inside `c`.
    fn put_inside(&mut self, e: D, c: D, init_in: Option<String>) {
        link(&mut self.inside, e, c, init_in.clone());
        link(&mut self.holding, c, e, init_in);
    }
}

/// `from` holds `to`'s object, or is inside it, as `init_in`'s write set it up. Linked again, it is set up only
/// when every write behind it was, by the same box.
fn link(links: &mut Links, from: D, to: D, init_in: Option<String>) {
    links
        .entry(from)
        .or_default()
        .entry(to)
        .and_modify(|held| *held = held.take().filter(|h| init_in.as_ref() == Some(h)))
        .or_insert(init_in);
}

/// The box that set up both links, when one box set up both.
fn both(a: Option<&String>, b: Option<&String>) -> Option<String> {
    a.filter(|&a| b == Some(a)).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ds: &[D]) -> BTreeSet<D> {
        ds.iter().copied().collect()
    }

    fn reached(objects: &Objects, d: D) -> Vec<D> {
        objects.reached(&[d], None).into_keys().collect()
    }

    #[test]
    fn data_holding_one_object_reach_each_other_and_an_element_reaches_only_what_holds_it() {
        let mut o = Objects::default();
        o.assign(1, &set(&[0]), None);
        o.contain(&set(&[2]), 1, None);
        assert_eq!(reached(&o, 0), vec![1]);
        assert_eq!(reached(&o, 1), vec![0]);
        assert_eq!(reached(&o, 2), vec![0, 1]);
    }

    #[test]
    fn a_datum_given_a_new_object_leaves_its_links_to_the_others() {
        let mut o = Objects::default();
        o.assign(1, &set(&[0]), None);
        o.contain(&set(&[2]), 0, None);
        o.contain(&set(&[0]), 3, None);
        o.leave(0);
        assert_eq!(reached(&o, 0), Vec::<D>::new());
        assert_eq!(reached(&o, 1), vec![3]);
        assert_eq!(reached(&o, 2), vec![1, 3]);
    }

    #[test]
    fn unlinking_ends_only_the_links_named_and_keeps_them_together() {
        let mut o = Objects::default();
        o.assign(1, &set(&[0, 2, 4]), None);
        o.contain(&set(&[3]), 1, None);
        o.unlink(1, &set(&[0, 4]), None);
        assert_eq!(reached(&o, 0), vec![4]);
        assert_eq!(reached(&o, 1), vec![2]);
        assert_eq!(reached(&o, 3), vec![1, 2]);
    }

    #[test]
    fn handing_over_moves_elements_to_what_still_holds_the_old_object() {
        let mut o = Objects::default();
        o.contain(&set(&[2]), 1, None);
        o.contain(&set(&[3]), 1, None);
        o.hand_over(1, &set(&[2]), &set(&[0]), None);
        assert_eq!(reached(&o, 2), vec![0]);
        assert_eq!(reached(&o, 3), vec![1]);
    }

    #[test]
    fn a_link_is_set_up_only_while_every_write_behind_it_is_by_the_same_box() {
        let init = "Cart#initialize";
        let other = "Tag#initialize";
        let mut o = Objects::default();
        o.assign(1, &set(&[0]), Some(init));
        assert_eq!(o.reached(&[0], Some(init)), BTreeMap::from([(1, true)]));
        o.assign(1, &set(&[0]), Some(other));
        assert_eq!(o.reached(&[0], Some(init)), BTreeMap::from([(1, false)]));
        assert_eq!(o.reached(&[0], None), BTreeMap::from([(1, false)]));
    }
}
