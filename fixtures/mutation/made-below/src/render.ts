function defaults() {
  return { clip: true, scale: 1 };
}

function configure(scale: number) {
  const config = defaults();
  config.clip = false;
  return { config, scale };
}

export function render(scale: number) {
  const job = configure(scale);
  return [job.config.clip, job.scale];
}
