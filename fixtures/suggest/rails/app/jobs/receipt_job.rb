class ReceiptJob < ApplicationJob
  def perform(order_id)
    Order.find(order_id)
  end
end
