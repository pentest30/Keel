namespace Parcels.Notes;

public sealed class GetAttribute(string text) : Attribute
{
    public string Text { get; } = text;
}
