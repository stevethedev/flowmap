export enum QueueName {
  CoverageExport = 'coverage-export',
  Digest = 'digest',
}

// The seam's types behind a star export: a lookup by type follows it (`Workspace::type_at`).
export * from './types'
