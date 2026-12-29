mod sum;

pub struct Item {
    pub price: u32,
}

pub struct Order {
    pub items: Vec<Item>,
    pub coupon: Option<String>,
}

pub struct Summary {
    pub total: u32,
    pub coupon: Option<String>,
}

pub fn summarize(order: Order) -> Summary {
    let Order { items, coupon } = order;
    let t = sum::total(&items);
    let summary = Summary { total: t, coupon };
    summary
}
