class OrdersController < ApplicationController
  def create
    order = Order.new(params.fetch(:item))
    order.save
    render json: order
  end

  def show
    render json: Order.find(params[:id])
  end
end
