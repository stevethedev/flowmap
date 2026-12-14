export function Review({ approve }: { approve: () => void }) {
  const confirm = () => approve()
  return <button onDoubleClick={confirm}>Approve</button>
}
