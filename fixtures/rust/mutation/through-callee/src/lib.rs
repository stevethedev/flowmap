pub struct Cart {
    pub items: Vec<String>,
}

pub fn add_to_cart(cart: &mut Cart, item: String) {
    push_item(cart, item);
}

fn push_item(cart: &mut Cart, item: String) {
    cart.items.push(item);
}
