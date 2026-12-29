mod store;

pub fn on_save(draft: String) -> store::Receipt {
    let confirmation = store::save(draft, store::Opts { tag: "note" });
    confirmation
}
