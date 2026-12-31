module Sum
  def self.total(items)
    sum = 0
    items.each { |item| sum += item.fetch(:price) }
    sum
  end
end
