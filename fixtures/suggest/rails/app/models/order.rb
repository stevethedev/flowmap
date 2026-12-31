class Order < ApplicationRecord
  def self.place(item)
    order = create(item: item)
    ReceiptJob.perform_later(order.id)
    order
  end
end
