use super::*;

use crate::{
    attachments::ImportedAsset,
    i18n::gettext,
    local_images::{Options, error},
};

#[derive(Clone, serde::Serialize)]
pub(crate) struct ImageRequest {
    pub model_id: String,
    pub model_name: String,
    pub source_id: Option<String>,
    pub options: Options,
}

impl ConversationRepository {
    pub(crate) fn image_request(&self, message: &str) -> Result<Option<ImageRequest>> {
        let row = self.connection.query_row(
            "SELECT model_id, model_name, source_id, options FROM image_requests WHERE message_id = ?1",
            [message],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get::<_, String>(3)?)),
        ).optional()?;
        row.map(|(model_id, model_name, source_id, options)| {
            Ok(ImageRequest {
                model_id,
                model_name,
                source_id,
                options: serde_json::from_str(&options)?,
            })
        })
        .transpose()
    }

    pub(crate) fn image_response_id(&self, message: &str) -> Result<Option<String>> {
        Ok(self
            .connection
            .query_row(
                "SELECT m.id FROM image_requests r JOIN messages m ON m.id = r.message_id
                WHERE m.parent_id = ?1 AND m.is_selected = 1",
                [message],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(crate) fn image_prompt_id(&self, message: &str) -> Result<String> {
        self.parent_id(message)?.ok_or(MooseError::MessageNotFound)
    }

    pub(crate) fn image_prompt(&self, message: &str) -> Result<String> {
        Ok(self.connection.query_row(
            "SELECT u.content FROM messages m JOIN messages u ON m.parent_id = u.id WHERE m.id = ?1",
            [message],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn begin_image(
        &self,
        conversation: &str,
        prompt: &str,
        mut request: ImageRequest,
        imported: Option<ImportedAsset>,
        retry: Option<&str>,
        edited: Option<&str>,
    ) -> Result<Message> {
        let transaction = self.connection.unchecked_transaction()?;
        let (user, assistant) = if let Some(retry) = retry {
            self.regenerate_message_inner(retry)?
        } else if let Some(edited) = edited {
            self.edit_message_inner(edited, prompt)?
        } else {
            self.create_exchange_inner(conversation, prompt)?
        };
        if user.conversation_id != conversation {
            return Err(MooseError::MessageNotFound);
        }
        if let Some(imported) = imported {
            request.source_id = Some(self.store_asset(imported, false)?.id);
        }
        if let Some(id) = request.source_id.as_deref() {
            if self.asset(id)?.kind != "image" {
                return Err(error(gettext("Choose an image to edit.")));
            }
        }

        transaction.execute(
            "INSERT INTO image_requests (message_id, model_id, model_name, source_id, options)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                assistant.id,
                request.model_id,
                request.model_name,
                request.source_id,
                serde_json::to_string(&request.options)?
            ],
        )?;
        self.remember_conversation(conversation)?;
        transaction.commit()?;
        Ok(assistant)
    }

    pub(crate) fn complete_image(&self, message: &str, imported: ImportedAsset) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        let assistant = self.get_message_required(message)?;
        if assistant.status != MessageStatus::Streaming || self.image_request(message)?.is_none() {
            return Err(MooseError::InvalidMessageStatus);
        }
        let asset = self.store_asset(imported, false)?;
        transaction.execute(
            "INSERT INTO message_assets (message_id, asset_id, position, text_only) VALUES (?1, ?2, 0, 0)",
            params![message, asset.id],
        )?;
        self.update_message(MessageUpdate::completed(
            message,
            gettext("Image generated."),
        ))?;
        transaction.commit()?;
        Ok(())
    }
}
