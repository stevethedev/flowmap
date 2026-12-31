class FakeReceiptJob < ApplicationJob
  def perform(order_id)
    order_id
  end
end
