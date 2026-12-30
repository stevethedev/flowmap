mod cards;

pub fn on_submit(name: String, email: String, phone: Option<String>) -> cards::Card {
    let card = cards::make_card(name, email, phone);
    card
}
