module Store
  def self.save(doc, opts)
    receipt = persist(doc, opts[:tag])
    receipt
  end

  def self.persist(record, tag)
    { id: record.length, tag: tag }
  end
end
