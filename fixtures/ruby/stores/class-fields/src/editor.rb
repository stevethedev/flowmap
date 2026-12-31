class Editor
  def initialize
    @state = { name: "untitled", zoom: 1 }
    @files = []
  end

  def label
    label = pack(@state.fetch(:name), @files)
    label
  end
end
