class Order
  def self.find(id)
    { id: id }
  end

  def initialize(item)
    @item = item
  end

  def save
    @saved = @item
  end
end
