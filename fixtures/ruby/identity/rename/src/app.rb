module App
  def self.on_save(draft)
    confirmation = Store.save(draft, { tag: "note" })
    confirmation
  end
end
