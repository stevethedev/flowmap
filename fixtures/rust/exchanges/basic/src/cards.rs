pub struct Card {
    pub name: String,
    pub email: String,
    pub phone: Option<String>,
}

pub fn make_card(name: String, email: String, phone: Option<String>) -> Card {
    let card = Card { name, email, phone };
    card
}
