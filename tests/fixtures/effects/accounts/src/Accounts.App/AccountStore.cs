using System.Data;
using System.Data.Common;

namespace Accounts.App;

/// <summary>Saves an identifier with the stored procedure of <c>sql/save_account.sql</c>.</summary>
public sealed class AccountStore(DbDataSource database) : IAccountStore
{
    public async Task<bool> SaveAsync(string id, CancellationToken stop)
    {
        try
        {
            await using var connection = await database.OpenConnectionAsync(stop);
            await using var command = connection.CreateCommand();
            command.CommandType = CommandType.StoredProcedure;
            command.CommandText = "save_account";
            var parameter = command.CreateParameter();
            parameter.ParameterName = "id";
            parameter.Value = id;
            command.Parameters.Add(parameter);
            await command.ExecuteNonQueryAsync(stop);
            return true;
        }
        catch (DbException)
        {
            return false;
        }
    }
}
