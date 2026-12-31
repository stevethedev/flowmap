require_relative "cards"

module App
  def self.on_submit(name, email, phone = nil)
    card = Cards.make_card(name, email, phone)
    card
  end
end
