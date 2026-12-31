class OrdersController < ApplicationController
  def create(params)
    order = Order.new(params.fetch(:item))
    order.save
    order
  end

  def show(id)
    Order.find(id)
  end
end
