class OrdersController < ApplicationController
  def create
    order = Order.place(params.fetch(:item))
    render json: order, status: :created
  end

  def show
    render json: Order.find(params[:id])
  end
end
