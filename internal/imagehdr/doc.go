// Package imagehdr reads what a raster image's first bytes say: its type (PNG, JPEG, GIF or WebP, from the
// magic bytes only) and its size, with the caps the host allows. It never decodes pixels, so a small file that
// expands huge is refused cheaply. A local image read (internal/workspace) and a fetched remote image
// (internal/remoteimage) meet the same rules here. Pure: it imports nothing of Fugue.
// Owner: workspace. Allowed callers: internal/workspace and internal/remoteimage.
package imagehdr
