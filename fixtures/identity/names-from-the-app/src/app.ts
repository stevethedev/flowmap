import { fetchUser } from './service'

// A name given in the app holds on every line (Rule 2.11): names.toml renames the
// datum onOpen calls profile, so the service's line and annotation say profile too.
export async function onOpen(id: string) {
  const profile = await fetchUser(id)
  return profile
}
