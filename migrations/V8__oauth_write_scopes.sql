-- One write scope per area instead of one per write tool. A grant keeps write access to an area only if it held every
-- old write scope of it.
UPDATE oauth_grants g SET scopes = array_to_string(array_remove(ARRAY(
    SELECT x FROM unnest(o.s) x WHERE x IN ('tasks', 'courses', 'chats', 'messages', 'files', 'mail', 'people', 'absences', 'choices', 'books')
) || ARRAY[
    CASE WHEN o.s @> '{upload,remove_file,toggle_turn_in,vote}' THEN 'classwork_write' END,
    CASE WHEN o.s @> '{send,edit,delete}' THEN 'chats_write' END,
    CASE WHEN 'mail_send' = ANY(o.s) THEN 'mail_write' END,
    CASE WHEN 'excuse' = ANY(o.s) THEN 'absences_write' END
], NULL), ' ')
FROM (SELECT id, string_to_array(scopes, ' ') AS s FROM oauth_grants) o
WHERE g.id = o.id;

DELETE FROM oauth_grants WHERE scopes = '';
