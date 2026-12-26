import ScreenModels

/// A line of a text in which nothing is hidden, for a quote or a row of a list.
func quote(_ text: String) -> Excerpt {
  guard let excerpt = MessageBody.text([.plain(text)]).excerpt() else { preconditionFailure("a text has an excerpt") }
  return excerpt
}

/// An address of the design's, all of which may be opened.
func link(_ address: String) -> Link {
  guard let link = Link.of(address) else { preconditionFailure("no link") }
  return link
}
