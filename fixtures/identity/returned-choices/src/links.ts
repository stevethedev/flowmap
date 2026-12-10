// Each branch returns profile(…) or null. A returned choice is one of its values, not a new
// datum made from the test (Rule 2.14), and profile's result from each call is one label,
// since toProfile returns them from different statements: alternatives (Rule 2.12).
export function toProfile(url: string) {
  const host = url.split('/')[2]
  if (host === 'x.com') return host.length > 0 ? profile('x', url) : null
  if (host === 'youtube.com') return profile('youtube', url)
  return null
}

function profile(platform: string, value: string) {
  return { platform, value }
}
