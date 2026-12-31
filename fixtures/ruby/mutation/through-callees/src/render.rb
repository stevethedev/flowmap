class Render
  def self.on_render(items)
    canvas = []
    paint(canvas, items)
    canvas
  end

  def self.paint(canvas, items)
    items.each { |item| add_line(canvas, item) }
    nil
  end

  def self.add_line(canvas, item)
    canvas << item
    nil
  end
end
