pub struct Opts {
    pub tag: &'static str,
}

pub struct Receipt {
    pub id: usize,
    pub tag: &'static str,
}

pub fn save(doc: String, opts: Opts) -> Receipt {
    let receipt = persist(doc, opts.tag);
    receipt
}

fn persist(record: String, tag: &'static str) -> Receipt {
    Receipt { id: record.len(), tag }
}
