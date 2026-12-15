use super::{InterfaceLanguage, Message as M};
use joytext::{directory::DirectoryError, search::SearchError, storage::StorageError};
use std::{borrow::Cow, io};

impl InterfaceLanguage {
    pub fn storage_error(self, error: &io::Error) -> Cow<'static, str> {
        let message = match error
            .get_ref()
            .and_then(|cause| cause.downcast_ref::<StorageError>())
        {
            Some(StorageError::NeedFilename) => M::NeedFilename,
            Some(StorageError::Utf32) => M::Utf32,
            Some(StorageError::InvalidUtf8Bom) => M::InvalidUtf8Bom,
            Some(StorageError::InvalidUtf16Le) => M::InvalidUtf16Le,
            Some(StorageError::InvalidUtf16Be) => M::InvalidUtf16Be,
            Some(StorageError::Undecodable) => M::Undecodable,
            Some(StorageError::LossyEncoding) => M::LossyEncoding,
            Some(StorageError::BinaryFile) => M::BinaryFile,
            Some(StorageError::CharacterNotEncodable) => M::CharacterNotEncodable,
            Some(StorageError::MissingParent) => M::MissingParent,
            Some(StorageError::ReadOnlyFile) => M::ReadOnlyFile,
            Some(StorageError::ExternalChange) => M::ExternalChange,
            Some(StorageError::NotRegularFile) => M::NotRegularFile,
            Some(StorageError::TooLarge) => {
                return Cow::Owned(
                    self.format(
                        M::FileTooLarge,
                        &[&joytext::storage::size_label(
                            joytext::storage::MAX_FILE_BYTES,
                        )],
                    )
                    .to_string(),
                );
            }
            Some(StorageError::OutOfMemory) => M::OutOfMemory,
            None => return Cow::Owned(error.to_string()),
        };
        Cow::Borrowed(self.text(message))
    }

    pub fn search_error(self, error: &SearchError) -> String {
        match error {
            SearchError::EmptyQuery => self.text(M::EnterQuery).into(),
            SearchError::InvalidRegex(error) => self.format(M::InvalidRegex, &[error]).to_string(),
            SearchError::Cancelled => self.text(M::SearchCanceled).into(),
        }
    }

    pub fn directory_error(self, error: &DirectoryError) -> String {
        match error {
            DirectoryError::Search(error) => self.search_error(error),
            DirectoryError::InvalidFilter(error) => {
                self.format(M::InvalidFilter, &[error]).to_string()
            }
            DirectoryError::OpenFolder(error) => {
                self.format(M::OpenFolderFailed, &[error]).to_string()
            }
            DirectoryError::ReadFolder(error) => {
                self.format(M::ReadFolderFailed, &[error]).to_string()
            }
            DirectoryError::Cancelled => self.text(M::ScanCanceled).into(),
        }
    }
}
