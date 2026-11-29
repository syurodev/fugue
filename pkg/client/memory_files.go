package client

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
)

const memoryExportFileMode = 0o600

// WriteMemoryExportFile writes exported Markdown bytes to path with mode 0600
// via a temp file in the same directory and an atomic rename.
func WriteMemoryExportFile(path string, content []byte) error {
	clean := filepath.Clean(path)
	tmpName, err := writeTempFile0600(filepath.Dir(clean), ".fugue-memory-export-*.tmp", content)
	if err != nil {
		return err
	}
	if err := os.Rename(tmpName, clean); err != nil {
		if rmErr := os.Remove(tmpName); rmErr != nil {
			return fmt.Errorf("rename export file: %w (cleanup: %w)", err, rmErr)
		}
		return fmt.Errorf("rename export file: %w", err)
	}
	return nil
}

func writeTempFile0600(dir, pattern string, content []byte) (tmpName string, retErr error) {
	tmp, err := os.CreateTemp(dir, pattern)
	if err != nil {
		return "", fmt.Errorf("create export temp file: %w", err)
	}
	tmpName = tmp.Name()
	defer func() {
		if retErr != nil {
			if rmErr := os.Remove(tmpName); rmErr != nil {
				retErr = fmt.Errorf("%w (remove temp: %w)", retErr, rmErr)
			}
		}
	}()
	if err := writeAndSyncTemp(tmp, content); err != nil {
		return "", err
	}
	return tmpName, nil
}

func writeAndSyncTemp(tmp *os.File, content []byte) error {
	if err := tmp.Chmod(memoryExportFileMode); err != nil {
		return closeWithErr("chmod export temp file", err, tmp.Close())
	}
	if _, err := tmp.Write(content); err != nil {
		return closeWithErr("write export temp file", err, tmp.Close())
	}
	if err := tmp.Sync(); err != nil {
		return closeWithErr("sync export temp file", err, tmp.Close())
	}
	if err := tmp.Close(); err != nil {
		return fmt.Errorf("close export temp file: %w", err)
	}
	return nil
}

func closeWithErr(op string, err, closeErr error) error {
	if closeErr != nil {
		return fmt.Errorf("%s: %w (close: %w)", op, err, closeErr)
	}
	return fmt.Errorf("%s: %w", op, err)
}

// ReadMemoryImportFile reads a picked Markdown import file, refusing any file
// larger than maxBytes (default MemoryImportMaxBytes when maxBytes <= 0).
func ReadMemoryImportFile(path string, maxBytes int64) (data []byte, retErr error) {
	if maxBytes <= 0 {
		maxBytes = MemoryImportMaxBytes
	}
	f, err := os.Open(filepath.Clean(path))
	if err != nil {
		return nil, fmt.Errorf("open memory import file: %w", err)
	}
	defer func() {
		if cerr := f.Close(); cerr != nil && retErr == nil {
			retErr = fmt.Errorf("close memory import file: %w", cerr)
		}
	}()
	info, err := f.Stat()
	if err != nil {
		return nil, fmt.Errorf("stat memory import file: %w", err)
	}
	if info.Size() > maxBytes {
		return nil, ErrMemoryImportFileTooLarge
	}
	data, err = io.ReadAll(io.LimitReader(f, maxBytes+1))
	if err != nil {
		return nil, fmt.Errorf("read memory import file: %w", err)
	}
	if int64(len(data)) > maxBytes {
		return nil, ErrMemoryImportFileTooLarge
	}
	return data, nil
}
