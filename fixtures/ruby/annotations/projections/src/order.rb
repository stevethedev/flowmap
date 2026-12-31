module Order
  def self.summarize(order)
    items = order.fetch(:items)
    coupon = order[:coupon]
    t = Sum.total(items)
    summary = { total: t, coupon: coupon }
    summary
  end
end
