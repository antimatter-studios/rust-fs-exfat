#ifndef FS_EXFAT_H
#define FS_EXFAT_H
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct FsExfat fs_exfat_t;
typedef struct FsExfatDirectory fs_exfat_dir_t;
typedef int (*fs_exfat_read_callback)(void *, uint64_t, uint8_t *, size_t);
typedef int (*fs_exfat_write_callback)(void *, uint64_t, const uint8_t *, size_t);
typedef int (*fs_exfat_flush_callback)(void *);

typedef struct {
    void *context;
    uint64_t size_bytes;
    fs_exfat_read_callback read;
} fs_exfat_callbacks;

typedef struct {
    void *context;
    uint64_t size_bytes;
    fs_exfat_read_callback read;
    fs_exfat_write_callback write;
    fs_exfat_flush_callback flush;
} fs_exfat_rw_callbacks;

typedef struct {
    int64_t unix_milliseconds;
    uint16_t year;
    uint16_t millisecond;
    int16_t utc_offset_minutes;
    uint8_t month, day, hour, minute, second, offset_known, present;
    uint8_t reserved[3];
} fs_exfat_timestamp;

typedef struct {
    uint64_t data_length;
    uint64_t valid_data_length;
    uint32_t first_cluster;
    uint16_t attributes;
    uint8_t is_directory;
    uint8_t no_fat_chain;
    fs_exfat_timestamp created, modified, accessed;
} fs_exfat_stat_t;

typedef struct {
    fs_exfat_stat_t stat;
    char name[1021];
    uint8_t reserved[3];
} fs_exfat_dir_entry;

typedef struct {
    uint64_t volume_bytes;
    uint64_t cluster_size;
    uint32_t cluster_count;
    uint32_t volume_serial;
    uint16_t volume_flags;
    uint16_t sector_size;
    uint8_t guid[16];
    uint8_t guid_present;
    char label[45];
    uint8_t reserved[6];
} fs_exfat_volume_info;

fs_exfat_t *fs_exfat_mount(const char *path, uint64_t offset);
fs_exfat_t *fs_exfat_mount_with_callbacks(const fs_exfat_callbacks *, uint64_t offset);
fs_exfat_t *fs_exfat_mount_rw(const char *path, uint64_t offset);
fs_exfat_t *fs_exfat_mount_rw_with_callbacks(const fs_exfat_rw_callbacks *, uint64_t offset);
int fs_exfat_flush(const fs_exfat_t *);
int fs_exfat_umount_checked(fs_exfat_t *);
void fs_exfat_umount(fs_exfat_t *);
int fs_exfat_get_volume_info(const fs_exfat_t *, fs_exfat_volume_info *);
int fs_exfat_stat(const fs_exfat_t *, const char *path, fs_exfat_stat_t *);
fs_exfat_dir_t *fs_exfat_dir_open(const fs_exfat_t *, const char *path);
int fs_exfat_dir_next(fs_exfat_dir_t *, fs_exfat_dir_entry *);
void fs_exfat_dir_close(fs_exfat_dir_t *);
int64_t fs_exfat_read_file(const fs_exfat_t *, const char *path, uint64_t offset, uint8_t *, size_t);
int fs_exfat_create(const fs_exfat_t *, const char *path);
int fs_exfat_mkdir(const fs_exfat_t *, const char *path);
int64_t fs_exfat_pwrite(const fs_exfat_t *, const char *path, uint64_t offset, const uint8_t *, size_t);
int64_t fs_exfat_write_file(const fs_exfat_t *, const char *path, const uint8_t *, size_t);
int fs_exfat_truncate(const fs_exfat_t *, const char *path, uint64_t length);
int fs_exfat_unlink(const fs_exfat_t *, const char *path);
int fs_exfat_rmdir(const fs_exfat_t *, const char *path);
int fs_exfat_rename(const fs_exfat_t *, const char *from, const char *to);
int fs_exfat_utimens(const fs_exfat_t *, const char *path, const fs_exfat_timestamp *created,
                     const fs_exfat_timestamp *modified, const fs_exfat_timestamp *accessed);
int fs_exfat_set_attributes(const fs_exfat_t *, const char *path, uint16_t attributes);
int fs_exfat_set_volume_label(const fs_exfat_t *, const char *label);
const char *fs_exfat_last_error(void);
int fs_exfat_last_errno(void);

/* The formatter. A zero option takes its default; NULL options take every
   default. Each returns 0, or -1 with fs_exfat_last_error() set. A callback
   device is described as for fs_exfat_mount_rw_with_callbacks. */
typedef struct {
    uint64_t size_bytes;       /* 0: the whole device */
    uint64_t alignment;        /* FAT and heap alignment in bytes; 0: the cluster size */
    uint64_t partition_offset; /* sectors; 0: none */
    uint32_t bytes_per_sector; /* 512, 1024, 2048 or 4096; 0: 512 */
    uint32_t cluster_size;     /* power of two up to 32 MiB; 0: by volume size */
    uint32_t volume_serial;
    uint8_t serial_present;    /* 0: serial from the date and time */
    uint8_t number_of_fats;    /* 0 or 1: one FAT; 2: TexFAT */
    uint8_t guid_present;      /* nonzero: write a Volume GUID entry */
    uint8_t reserved;
    uint8_t guid[16];
    const char *label;         /* UTF-8, at most 11 UTF-16 units; NULL: no label entry */
} fs_exfat_format_options;

/* Formats the file or device at `path`. A path in use (mounted, attached to a
 * loop device, held by the kernel, locked), or whose use cannot be found out, is
 * refused with EBUSY and nothing is written. An image that cannot be locked is
 * formatted all the same. Not seen: another computer using the same disk, and a
 * program that takes no file lock on an image. ON WINDOWS, AND ON A UNIX THAT IS
 * NOT LINUX OR MACOS, A DISK OR A VOLUME IS NOT CHECKED: the caller must know that
 * nothing uses it. The callback form has no path to ask about: THE CALLER MUST
 * KNOW THAT NOTHING ELSE USES THE DEVICE. */
int fs_exfat_mkfs(const char *path, const fs_exfat_format_options *);
int fs_exfat_mkfs_with_callbacks(const fs_exfat_rw_callbacks *, const fs_exfat_format_options *);

#ifdef __cplusplus
}
#endif
#endif
