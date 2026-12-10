import { toProfile } from './links'

export function onParse(url: string) {
  const found = toProfile(url)
  return found
}
