module Cards
  def self.make_card(name, email, phone = nil)
    { name: name, email: email, phone: phone }
  end
end
