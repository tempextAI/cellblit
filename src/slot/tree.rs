use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use crate::slot::resolve::{
    ClaimId, MountError, Placed, Placement, Resolution, contains, resolve, validate_path,
};

/// Host mount value retained while a claim shows in a [`Slot`].
pub trait Mount<I> {
    /// Accept a new slot input in place and return `true`, or return `false` to
    /// re-render the claim with the new input.
    ///
    /// When re-rendering, the new mount is constructed before the old mount is
    /// detached and dropped, so nested slots stay mounted across the update.
    fn set_input(&self, _input: &I) -> bool {
        false
    }

    /// Called when the slot detaches this mount before dropping it.
    fn on_detach(&self) {}
}

/// Ordered entry inside a mounted [`Slot`]'s composition sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlotPart<M> {
    /// A mounted plugin claim.
    Mount(M),
    /// The host slot's own content (omitted while replaced).
    Content,
}

trait DeferCallback<I, M> {
    fn call(&self, tree: Rc<Tree<I, M>>);
}

impl<I, M, F: Fn(Rc<Tree<I, M>>) + 'static> DeferCallback<I, M> for F {
    fn call(&self, tree: Rc<Tree<I, M>>) {
        self(tree);
    }
}

type RenderFn<I, M> = Box<dyn Fn(&I, WeakSlot<I, M>) -> M>;
type Claims<I, M> = Vec<Rc<Claim<I, M>>>;
type OwnerEntry<I, M> = (Rc<str>, Claims<I, M>);
type Owners<I, M> = Vec<OwnerEntry<I, M>>;
type DeferFn<I, M> = Box<dyn DeferCallback<I, M>>;

struct Claim<I, M> {
    id: ClaimId,
    placement: Placement,
    render: RenderFn<I, M>,
}

struct Resolved<I, M> {
    claims: Claims<I, M>,
    resolution: Resolution,
}

/// Hierarchical slot tree coordinating owners, claims, mounted slots, and settlement.
///
/// Claims are ordered by owner precedence (set via [`Tree::order`], else open
/// order), then by claim registration order within each owner. Changes made
/// through a slot ([`Tree::mount`], [`Slot::mount`], [`Slot::set_input`]) or in
/// a [`Tree::batch`] settle before returning. External changes (`Owner::claim`,
/// `Owner::unclaim`, `Owner::reset`, `Owner::remove`, `Tree::order`,
/// `Tree::clear`, or dropping the last slot of a path) mark the resolution
/// stale and invoke the deferred settle callback if one was configured via
/// [`Tree::with_defer`].
pub struct Tree<I, M> {
    this: Weak<Self>,
    owners: RefCell<Owners<I, M>>,
    ranking: RefCell<Vec<Rc<str>>>,
    claims: Cell<u64>,
    mounted: RefCell<HashMap<Rc<str>, usize>>,
    slots: RefCell<Vec<Weak<SlotInner<I, M>>>>,
    stale: RefCell<Vec<Weak<SlotInner<I, M>>>>,
    resolved: RefCell<Option<Rc<Resolved<I, M>>>>,
    walk: RefCell<Vec<Rc<M>>>,
    parts_walk: RefCell<Vec<SlotPart<Rc<M>>>>,
    generation: Cell<u64>,
    defer: Option<DeferFn<I, M>>,
    deferred: Cell<bool>,
    settling: Cell<bool>,
}

impl<I, M> Tree<I, M> {
    fn invalidate(&self) {
        self.resolved.replace(None);
        self.generation.set(self.generation.get().saturating_add(1));
    }

    fn changed(&self) {
        self.invalidate();
        if !self.settling.get() && !self.deferred.get() {
            if let Some(defer) = &self.defer {
                if let Some(tree) = self.this.upgrade() {
                    self.deferred.set(true);
                    defer.call(tree);
                }
            }
        }
    }

    fn open(&self, id: &str) -> usize {
        let mut owners = self.owners.borrow_mut();
        if let Some(at) = owners.iter().position(|(owner, _)| &**owner == id) {
            return at;
        }
        let ranking = self.ranking.borrow();
        let mut later = ranking.iter().skip_while(|listed| &***listed != id).skip(1);
        let at = later
            .find_map(|listed| owners.iter().position(|(owner, _)| owner == listed))
            .unwrap_or(owners.len());
        owners.insert(at, (Rc::from(id), Vec::new()));
        at
    }

    fn rank(&self) -> bool {
        let mut owners = self.owners.borrow_mut();
        let ranking = self.ranking.borrow();
        let listed_positions = || {
            ranking
                .iter()
                .filter_map(|id| owners.iter().position(|(owner, _)| owner == id))
        };
        if listed_positions().is_sorted() {
            return false;
        }
        let listed: Vec<usize> = listed_positions().collect();
        let mut places = listed.clone();
        places.sort_unstable();
        let mut taken: Vec<Option<OwnerEntry<I, M>>> = owners.drain(..).map(Some).collect();
        let mut from: Vec<usize> = (0..taken.len()).collect();
        for (&place, &owner) in places.iter().zip(&listed) {
            if let Some(slot) = from.get_mut(place) {
                *slot = owner;
            }
        }
        owners.extend(
            from.into_iter()
                .filter_map(|at| taken.get_mut(at).and_then(Option::take)),
        );
        true
    }
}

impl<I: Clone + PartialEq + 'static, M: Mount<I> + 'static> Tree<I, M> {
    /// Create a new empty slot tree with no deferred settle callback.
    #[must_use]
    pub fn new() -> Rc<Self> {
        Self::build(None)
    }

    /// Create a new empty slot tree that queues settles via `defer`.
    #[must_use]
    pub fn with_defer(defer: impl Fn(Rc<Self>) + 'static) -> Rc<Self> {
        Self::build(Some(Box::new(defer)))
    }

    fn build(defer: Option<DeferFn<I, M>>) -> Rc<Self> {
        Rc::new_cyclic(|this| Self {
            this: this.clone(),
            owners: RefCell::default(),
            ranking: RefCell::default(),
            claims: Cell::new(0),
            mounted: RefCell::default(),
            slots: RefCell::default(),
            stale: RefCell::default(),
            resolved: RefCell::default(),
            walk: RefCell::default(),
            parts_walk: RefCell::default(),
            generation: Cell::new(1),
            defer,
            deferred: Cell::new(false),
            settling: Cell::new(false),
        })
    }

    /// Open owner `id` in its ranked place, or return a handle to the open owner.
    #[must_use]
    pub fn owner(self: &Rc<Self>, id: &str) -> Owner<I, M> {
        let at = self.open(id);
        let id = self
            .owners
            .borrow()
            .get(at)
            .map_or_else(|| Rc::from(id), |(owner, _)| owner.clone());
        Owner {
            tree: Rc::clone(self),
            id,
        }
    }

    /// Set the owner precedence order without moving unlisted owners.
    ///
    /// Duplicate entries in `ids` keep their first occurrence. The ranking is
    /// retained so listed owners that open later take their ranked place.
    pub fn order(&self, ids: &[&str]) {
        let unique = || {
            ids.iter()
                .enumerate()
                .filter(|&(at, id)| !ids[..at].contains(id))
                .map(|(_, id)| *id)
        };
        let mut ranking = self.ranking.borrow_mut();
        if unique().eq(ranking.iter().map(|id| &**id)) {
            return;
        }
        let owners = self.owners.borrow();
        let mut unique_len = 0;
        for (at, id) in unique().enumerate() {
            unique_len = at + 1;
            if let Some(from) = ranking[at..].iter().position(|listed| &**listed == id) {
                ranking.swap(at, at + from);
            } else {
                let open = owners
                    .iter()
                    .find(|(owner, _)| &**owner == id)
                    .map(|(owner, _)| owner.clone());
                ranking.insert(at, open.unwrap_or_else(|| Rc::from(id)));
            }
        }
        ranking.truncate(unique_len);
        drop((ranking, owners));
        if self.rank() {
            self.changed();
        }
    }

    /// Remove every owner while keeping the [`Tree::order`] ranking.
    pub fn clear(&self) {
        let owners = self.owners.take();
        if owners.iter().any(|(_, claims)| !claims.is_empty()) {
            self.changed();
        }
    }

    /// Mount one instance of host slot `path` with initial `input` and settle.
    ///
    /// Returns [`MountError::InvalidPath`] if `path` contains an empty dot segment.
    pub fn mount(self: &Rc<Self>, path: &str, input: I) -> Result<Slot<I, M>, MountError> {
        validate_path(path)?;
        let path_rc = self
            .mounted
            .borrow()
            .get_key_value(path)
            .map_or_else(|| Rc::from(path), |(existing, _)| existing.clone());
        let inner = Rc::new(SlotInner {
            tree: Rc::clone(self),
            path: path_rc.clone(),
            input: RefCell::new(input),
            version: Cell::new(0),
            shown: RefCell::default(),
            ordered_parts: RefCell::new(vec![None]),
            seen: Cell::new(0),
        });
        let count = *self
            .mounted
            .borrow_mut()
            .entry(path_rc)
            .and_modify(|count| *count += 1)
            .or_insert(1);
        if count == 1 {
            self.invalidate();
        }
        self.slots.borrow_mut().push(Rc::downgrade(&inner));
        self.settle();
        Ok(Slot(inner))
    }

    /// Run `f` while deferring intermediate settles, then settle once on exit.
    pub fn batch<T>(&self, f: impl FnOnce() -> T) -> T {
        if self.settling.replace(true) {
            return f();
        }
        let value = {
            let _guard = Settling(&self.settling);
            f()
        };
        self.settle();
        value
    }

    /// Apply pending changes to every mounted slot in place.
    pub fn settle(&self) {
        if self.settling.replace(true) {
            return;
        }
        self.deferred.set(false);
        let _guard = Settling(&self.settling);
        let claim_count: usize = self
            .owners
            .borrow()
            .iter()
            .map(|(_, claims)| claims.len())
            .sum();
        let passes = 2 * claim_count + self.slots.borrow().len() + 2;
        for _ in 0..passes {
            let generation = self.generation.get();
            let mut stale = self.stale.take();
            {
                let mut slots = self.slots.borrow_mut();
                slots.retain(|slot| slot.strong_count() > 0);
                for slot in slots.iter() {
                    if slot
                        .upgrade()
                        .is_some_and(|mounted| mounted.seen.get() != generation)
                    {
                        stale.push(slot.clone());
                    }
                }
            }
            let done = stale.is_empty();
            for weak in &stale {
                if let Some(slot) = weak.upgrade() {
                    slot.sync();
                }
            }
            stale.clear();
            *self.stale.borrow_mut() = stale;
            if done {
                break;
            }
        }
    }

    /// Resolve current claims against mounted paths, mapped to [`ClaimId`].
    #[must_use]
    pub fn resolution(&self) -> Resolution<ClaimId> {
        let resolved = self.resolved();
        resolved.resolution.map(|index| {
            resolved
                .claims
                .get(index)
                .map_or(ClaimId(u64::MAX), |claim| claim.id)
        })
    }

    fn resolved(&self) -> Rc<Resolved<I, M>> {
        if let Some(resolved) = self.resolved.borrow().clone() {
            return resolved;
        }
        let claims: Vec<_> = self
            .owners
            .borrow()
            .iter()
            .flat_map(|(_, claims)| claims.iter().cloned())
            .collect();
        let placements: Vec<&Placement> = claims.iter().map(|claim| &claim.placement).collect();
        let resolution = {
            let mounted = self.mounted.borrow();
            let mounted_paths: Vec<&str> = mounted.keys().map(|path| &**path).collect();
            resolve(&mounted_paths, &placements)
        };
        let resolved = Rc::new(Resolved { claims, resolution });
        *self.resolved.borrow_mut() = Some(resolved.clone());
        resolved
    }
}

/// Releases `settling` even if a callback unwinds so the tree stays usable.
struct Settling<'a>(&'a Cell<bool>);

impl Drop for Settling<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// Handle for one plugin/owner opening inside a [`Tree`].
///
/// Once removed via [`Owner::remove`] or [`Tree::clear`], existing handles to
/// that opening become no-ops even if [`Tree::owner`] opens the same id again.
pub struct Owner<I, M> {
    tree: Rc<Tree<I, M>>,
    id: Rc<str>,
}

impl<I, M> Owner<I, M> {
    /// Register a claim with `placement` and `render` factory.
    ///
    /// Returns [`MountError::InvalidPath`] if `placement.target` contains an
    /// empty dot segment.
    pub fn claim(
        &self,
        placement: Placement,
        render: impl Fn(&I, WeakSlot<I, M>) -> M + 'static,
    ) -> Result<ClaimId, MountError> {
        validate_path(&placement.target)?;
        let id = ClaimId(self.tree.claims.get());
        self.tree.claims.set(id.0.saturating_add(1));
        let mut owners = self.tree.owners.borrow_mut();
        let Some(at) = self.place(&owners) else {
            return Ok(id);
        };
        if let Some((_, claims)) = owners.get_mut(at) {
            claims.push(Rc::new(Claim {
                id,
                placement,
                render: Box::new(render),
            }));
        }
        drop(owners);
        self.tree.changed();
        Ok(id)
    }

    /// Remove a single claim owned by this opening; returns `true` if found.
    #[must_use]
    pub fn unclaim(&self, id: ClaimId) -> bool {
        let removed = {
            let mut owners = self.tree.owners.borrow_mut();
            self.place(&owners).and_then(|at| {
                let claims = &mut owners.get_mut(at)?.1;
                let pos = claims.iter().position(|claim| claim.id == id)?;
                Some(claims.remove(pos))
            })
        };
        let Some(claim) = removed else {
            return false;
        };
        self.tree.changed();
        drop(claim);
        true
    }

    /// Clear all claims for this owner while keeping its position in the tree.
    pub fn reset(&self) {
        let cleared = {
            let mut owners = self.tree.owners.borrow_mut();
            self.place(&owners)
                .and_then(|at| Some(std::mem::take(&mut owners.get_mut(at)?.1)))
        };
        if cleared.is_some_and(|claims| !claims.is_empty()) {
            self.tree.changed();
        }
    }

    /// Remove this owner and its claims; existing handles become no-ops.
    pub fn remove(&self) {
        let mut owners = self.tree.owners.borrow_mut();
        let Some(at) = self.place(&owners) else {
            return;
        };
        let (_, dropped) = owners.remove(at);
        drop(owners);
        if !dropped.is_empty() {
            self.tree.changed();
        }
    }

    fn place(&self, owners: &Owners<I, M>) -> Option<usize> {
        owners
            .iter()
            .position(|(owner, _)| Rc::ptr_eq(owner, &self.id))
    }
}

struct Shown<M> {
    claim: ClaimId,
    mount: Rc<M>,
    input: u64,
}

struct SlotInner<I, M> {
    tree: Rc<Tree<I, M>>,
    path: Rc<str>,
    input: RefCell<I>,
    version: Cell<u64>,
    shown: RefCell<Vec<Shown<M>>>,
    ordered_parts: RefCell<Vec<Option<ClaimId>>>,
    seen: Cell<u64>,
}

impl<I, M> Drop for SlotInner<I, M> {
    fn drop(&mut self) {
        let mut mounted = self.tree.mounted.borrow_mut();
        let Some(count) = mounted.get_mut(&*self.path) else {
            return;
        };
        *count = count.saturating_sub(1);
        if *count == 0 {
            mounted.remove(&*self.path);
            drop(mounted);
            self.tree.changed();
        }
    }
}

impl<I: Clone + PartialEq + 'static, M: Mount<I> + 'static> SlotInner<I, M> {
    fn sync(self: &Rc<Self>) {
        let tree = &self.tree;
        let (generation, version) = (tree.generation.get(), self.version.get());
        let current = || tree.generation.get() == generation && self.version.get() == version;
        let resolved = tree.resolved();
        let empty = Placed::default();
        let placed = resolved
            .resolution
            .placed
            .get(&*self.path)
            .unwrap_or(&empty);

        let inside = placed.replace.is_none();
        let (prepend, append) = if inside {
            (&placed.prepend[..], &placed.append[..])
        } else {
            (&[][..], &[][..])
        };
        let parts = || {
            placed
                .before
                .iter()
                .copied()
                .map(Some)
                .chain(placed.replace.map(Some))
                .chain(prepend.iter().copied().map(Some))
                .chain(inside.then_some(None))
                .chain(append.iter().copied().map(Some))
                .chain(placed.after.iter().copied().map(Some))
        };
        let claim_id = |index: usize| resolved.claims.get(index).map(|claim| claim.id);
        let wanted = |id: ClaimId| parts().flatten().any(|index| claim_id(index) == Some(id));

        let dropped: Vec<_> = self
            .shown
            .borrow_mut()
            .extract_if(.., |shown| !wanted(shown.claim))
            .collect();
        for shown in &dropped {
            shown.mount.on_detach();
        }
        drop(dropped);
        if !current() {
            return;
        }

        for index in parts().flatten() {
            let Some(claim) = resolved.claims.get(index) else {
                continue;
            };
            let old = self
                .shown
                .borrow()
                .iter()
                .find(|shown| shown.claim == claim.id)
                .map(|shown| (shown.input, shown.mount.clone()));
            if old.as_ref().is_some_and(|(input, _)| *input == version) {
                continue;
            }
            let input = self.input.borrow().clone();
            let kept = old
                .as_ref()
                .is_some_and(|(_, mount)| mount.set_input(&input));
            if !kept && !current() {
                break;
            }
            let mount = (!kept).then(|| Rc::new((claim.render)(&input, self.downgrade())));
            let mut shown = self.shown.borrow_mut();
            let replaced =
                if let Some(entry) = shown.iter_mut().find(|entry| entry.claim == claim.id) {
                    entry.input = version;
                    mount.map(|next| std::mem::replace(&mut entry.mount, next))
                } else {
                    if let Some(next) = mount {
                        shown.push(Shown {
                            claim: claim.id,
                            mount: next,
                            input: version,
                        });
                    }
                    None
                };
            drop(shown);
            if let Some(prev) = replaced {
                prev.on_detach();
                drop(prev);
            }
            drop(old);
            if !current() {
                break;
            }
        }

        let mut ordered = self.ordered_parts.borrow_mut();
        ordered.clear();
        for part in parts() {
            match part {
                None => ordered.push(None),
                Some(index) => {
                    if let Some(id) = claim_id(index) {
                        ordered.push(Some(id));
                    }
                }
            }
        }
        drop(ordered);

        if current() {
            self.seen.set(generation);
        }
    }

    fn downgrade(self: &Rc<Self>) -> WeakSlot<I, M> {
        WeakSlot(Rc::downgrade(self), self.path.clone())
    }
}

/// Mounted slot instance; dropping the last slot for a path unmounts that path.
pub struct Slot<I, M>(Rc<SlotInner<I, M>>);

impl<I, M> Clone for Slot<I, M> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<I: Clone + PartialEq + 'static, M: Mount<I> + 'static> Slot<I, M> {
    /// Mounted dot-separated path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.0.path
    }

    /// Mount a child slot whose path strictly extends this slot's path.
    ///
    /// Returns [`MountError::InvalidPath`] for malformed paths and
    /// [`MountError::NotContained`] when `path` does not extend `self.path()`.
    pub fn mount(&self, path: &str, input: I) -> Result<Self, MountError> {
        if !contains(&self.0.path, validate_path(path)?) {
            return Err(MountError::NotContained {
                path: path.to_owned(),
                within: self.0.path.to_string(),
            });
        }
        self.0.tree.mount(path, input)
    }

    /// Return a non-owning handle that does not keep this slot mounted.
    #[must_use]
    pub fn downgrade(&self) -> WeakSlot<I, M> {
        self.0.downgrade()
    }

    /// Update this slot's input and settle immediately when `input` changed.
    pub fn set_input(&self, input: I) {
        if *self.0.input.borrow() == input {
            return;
        }
        drop(self.0.input.replace(input));
        self.0.version.set(self.0.version.get().saturating_add(1));
        self.0.seen.set(0);
        self.0.tree.settle();
    }

    /// Visit each claim currently mounted in this slot; `f` may mutate the tree.
    pub fn each(&self, mut f: impl FnMut(&M)) {
        let mut mounts = std::mem::take(&mut *self.0.tree.walk.borrow_mut());
        mounts.extend(
            self.0
                .shown
                .borrow()
                .iter()
                .map(|shown| shown.mount.clone()),
        );
        for mount in &mounts {
            f(mount);
        }
        mounts.clear();
        let mut walk = self.0.tree.walk.borrow_mut();
        if walk.capacity() < mounts.capacity() {
            *walk = mounts;
        }
    }

    /// Visit the ordered composition sequence (`before`, `replace` or
    /// `prepend`/`Content`/`append`, `after`); `f` may safely inspect the tree.
    pub fn visit_parts(&self, mut f: impl FnMut(SlotPart<&M>)) {
        let mut snapshot = std::mem::take(&mut *self.0.tree.parts_walk.borrow_mut());
        {
            let ordered = self.0.ordered_parts.borrow();
            let shown = self.0.shown.borrow();
            for entry in ordered.iter() {
                match entry {
                    None => snapshot.push(SlotPart::Content),
                    Some(id) => {
                        if let Some(found) = shown.iter().find(|s| s.claim == *id) {
                            snapshot.push(SlotPart::Mount(found.mount.clone()));
                        }
                    }
                }
            }
        }
        for part in &snapshot {
            match part {
                SlotPart::Content => f(SlotPart::Content),
                SlotPart::Mount(mount) => f(SlotPart::Mount(mount)),
            }
        }
        snapshot.clear();
        let mut parts_walk = self.0.tree.parts_walk.borrow_mut();
        if parts_walk.capacity() < snapshot.capacity() {
            *parts_walk = snapshot;
        }
    }

    /// Snapshot the ordered composition sequence as owned `Rc<M>` handles.
    #[must_use]
    pub fn parts(&self) -> Vec<SlotPart<Rc<M>>> {
        let ordered = self.0.ordered_parts.borrow();
        let shown = self.0.shown.borrow();
        let mut result = Vec::with_capacity(ordered.len());
        for entry in ordered.iter() {
            match entry {
                None => result.push(SlotPart::Content),
                Some(id) => {
                    if let Some(found) = shown.iter().find(|s| s.claim == *id) {
                        result.push(SlotPart::Mount(found.mount.clone()));
                    }
                }
            }
        }
        result
    }

    /// Whether no plugin claims currently show in this slot.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.shown.borrow().is_empty()
    }
}

/// Non-owning handle to a [`Slot`] created by [`Slot::downgrade`].
pub struct WeakSlot<I, M>(Weak<SlotInner<I, M>>, Rc<str>);

impl<I, M> Clone for WeakSlot<I, M> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), self.1.clone())
    }
}

impl<I, M> WeakSlot<I, M> {
    /// Upgrade to a strong [`Slot`] while it remains mounted.
    #[must_use]
    pub fn upgrade(&self) -> Option<Slot<I, M>> {
        self.0.upgrade().map(Slot)
    }
}

impl<I: Clone + PartialEq + 'static, M: Mount<I> + 'static> WeakSlot<I, M> {
    /// Mount a child slot if still mounted; validates `path` before checking liveness.
    pub fn mount(&self, path: &str, input: I) -> Result<Slot<I, M>, MountError> {
        validate_path(path)?;
        self.upgrade().map_or_else(
            || {
                Err(MountError::Unmounted {
                    path: path.to_owned(),
                    within: self.1.to_string(),
                })
            },
            |slot| slot.mount(path, input),
        )
    }
}
