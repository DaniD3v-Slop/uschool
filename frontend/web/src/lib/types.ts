import type { components } from './openapi'

/** The server's types, generated from docs/openapi.json by `just api-types`. */
export type Schemas = components['schemas']

export type Me = Schemas['microsoft.Me']

export type DeviceLogin = Schemas['Device']

export type ChatKind = Schemas['microsoft.ChatKind']
export type Chat = Schemas['microsoft.Chat']
export type CardBlock = Schemas['microsoft.Block']
export type CardAction = Schemas['microsoft.Action']
export type Card = Schemas['microsoft.Card']
export type MessageFile = Schemas['microsoft.ChatFile']
export type Message = Schemas['microsoft.Message']
export type MessagePage = Schemas['microsoft.Messages']

/** `name` is the own display name when one is set, `original` Microsoft's; `hidden` ones are folded away and muted. */
export type Channel = Omit<Schemas['microsoft.Team'], 'channels'>
export type Team = Channel & { channels: Channel[] }

/** A Teams team or Moodle course; `id` is `teams:{team}` or `moodle:{course}`. */
export type Course = Schemas['Page_Course']['items'][number]

export type Resource = Schemas['microsoft.Resource']
export type Assignment = Schemas['microsoft.Assignment']
export type AssignmentDetail = Schemas['microsoft.AssignmentDetail']

/** A Teams or Moodle assignment in one shape; `id` and `course.id` start with the source. */
export type Task = Schemas['Page_Task']['items'][number]

/** A list from several services; `failed` holds the error bodies of those that failed. */
export type Page<T> = { items: T[]; failed?: Schemas['ErrorBody'][] }

export type DriveItem = Schemas['microsoft.Item']
export type Folder = Schemas['microsoft.Folder']
export type ChannelFolder = Schemas['microsoft.ChannelFolder']

export type MailAddress = Schemas['microsoft.Address']
/** `user`: a school account, chats open with it. */
export type Person = Schemas['microsoft.Person']
export type MailSummary = Schemas['microsoft.MailSummary']
export type MailPage = Schemas['microsoft.Mails']
export type MailThread = Schemas['microsoft.Thread']
export type MailMode = Schemas['microsoft.Mode']
export type MailFile = Schemas['microsoft.Attachment']
export type MailFolder = 'inbox' | 'sent' | 'archive'
export type Mail = Schemas['microsoft.Mail']
